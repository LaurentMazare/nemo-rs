//! Offline and incremental text normalization with exported NeMo grammars.
mod error;
mod fst;
mod token;

pub use error::{Error, Result};
pub use fst::Fst;
use fst::Machine;
use std::path::Path;

/// Immutable graphs shared between independent utterances.
pub struct Normalizer {
    classifier: Fst,
    verbalizer: Fst,
    post: Option<Fst>,
}

impl Normalizer {
    /// Assemble a classifier, verbalizer and optional postprocessor from the same grammar.
    pub fn new(classifier: Fst, verbalizer: Fst, post: Option<Fst>) -> Self {
        Self {
            classifier,
            verbalizer,
            post,
        }
    }

    /// Read classify.fst, verbalize.fst and optional post.fst from a grammar directory.
    pub fn load(directory: impl AsRef<Path>) -> Result<Self> {
        let read = |name: &str| Fst::read(directory.as_ref().join(name));
        Ok(Self::new(
            read("classify.fst")?,
            read("verbalize.fst")?,
            directory
                .as_ref()
                .join("post.fst")
                .try_exists()?
                .then(|| read("post.fst"))
                .transpose()?,
        ))
    }

    /// Normalize one utterance with the same pipeline as streaming.
    pub fn normalize(&self, text: &str) -> Result<String> {
        let mut stream = self.stream();
        let mut result = stream.push(text)?;
        result.push_str(&stream.finish()?);
        Ok(result)
    }

    /// Start a new independent utterance.
    pub fn stream(&self) -> Stream<'_> {
        Stream {
            classifier: self.classifier.machine(),
            verbalizer: self.verbalizer.machine(),
            post: self.post.as_ref().map(Fst::machine),
            started: false,
            spoken: false,
            whitespace: String::new(),
            tagged: vec![],
            output: vec![],
        }
    }
}

/// A single utterance. Discard the stream after an error.
pub struct Stream<'a> {
    classifier: Machine<'a>,
    verbalizer: Machine<'a>,
    post: Option<Machine<'a>>,
    started: bool,
    spoken: bool,
    whitespace: String,
    tagged: Vec<u8>,
    output: Vec<u8>,
}

impl Stream<'_> {
    /// Feed a UTF-8 chunk and return only newly committed text, possibly empty.
    pub fn push(&mut self, chunk: &str) -> Result<String> {
        if chunk.contains('\0') {
            return Err(Error::NulInput);
        }
        // Defer trailing whitespace until we know it is internal. Keep
        // the dense workspace through the entire chunk, then release it
        // before invoking the verbalizer and postprocessor.
        let chunk = if self.started {
            chunk
        } else {
            chunk.trim_start()
        };
        let text = chunk.trim_end();
        if !text.is_empty() {
            self.started = true;
            let old = self.tagged.len();
            let bytes = self.whitespace.bytes().chain(text.bytes());
            if !self.classifier.run(bytes, &mut self.tagged)? {
                return Err(Error::NoClassification);
            }
            self.whitespace.clear();
            if self.tagged[old..].contains(&b'}') {
                self.verbalize()?;
            }
        }
        if self.started {
            self.whitespace.push_str(&chunk[text.len()..]);
        }
        self.take_output()
    }

    /// Select the best final paths, flush the last token and consume the stream.
    pub fn finish(mut self) -> Result<String> {
        if self.started {
            if !self.classifier.step(0, &mut self.tagged)? {
                return Err(Error::NoClassification);
            }
            self.verbalize()?;
            if !std::str::from_utf8(&self.tagged)?.trim().is_empty() {
                return Err(Error::IncompleteToken);
            }
        }
        if let (true, Some(post)) = (self.spoken, &mut self.post) {
            if !post.step(0, &mut self.output)? {
                return Err(Error::Postprocessing);
            }
        }
        Ok(String::from_utf8(self.output)?)
    }

    fn take_output(&mut self) -> Result<String> {
        let n = match std::str::from_utf8(&self.output) {
            Ok(s) => s.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(e) => return Err(e.into()),
        };
        Ok(String::from_utf8(self.output.drain(..n).collect())?)
    }

    fn verbalize(&mut self) -> Result<()> {
        // Only parse through the last closing brace. Any trailing partial
        // UTF-8 sequence belongs to an unfinished token.
        let Some(end) = self.tagged.iter().rposition(|&x| x == b'}') else {
            return Ok(());
        };
        let mut t = std::str::from_utf8(&self.tagged[..=end])?;
        while !t.is_empty() {
            let mut rest = t
                .trim_start()
                .strip_prefix("tokens {")
                .ok_or(Error::InvalidToken("missing token wrapper"))?;
            let options = match token::record(&mut rest) {
                Ok((_, options)) => options,
                Err(Error::IncompleteToken) => break,
                Err(e) => return Err(e),
            };
            t = rest;
            let mut spoken = None;
            for fields in options {
                spoken = self
                    .verbalizer
                    .rewrite(&format!(" tokens {{ {fields} }} "))?;
                if spoken.is_some() {
                    break;
                }
            }
            let spoken = spoken.ok_or(Error::NoVerbalization)?;

            for word in spoken.split(' ').filter(|s| !s.is_empty()) {
                let space = self.spoken.then_some(b' ');
                let bytes = space.into_iter().chain(word.bytes());
                if let Some(post) = &mut self.post {
                    if !post.run(bytes, &mut self.output)? {
                        return Err(Error::Postprocessing);
                    }
                } else {
                    self.output.extend(bytes);
                }
                self.spoken = true;
            }
        }
        self.tagged.drain(..end + 1 - t.len());
        Ok(())
    }
}

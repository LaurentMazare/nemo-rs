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
    /// Read classify.fst, verbalize.fst and optional post.fst from a grammar directory.
    pub fn load(directory: impl AsRef<Path>) -> Result<Self> {
        let read = |name: &str| Fst::read(directory.as_ref().join(name));
        Ok(Self {
            classifier: read("classify.fst")?,
            verbalizer: read("verbalize.fst")?,
            post: directory
                .as_ref()
                .join("post.fst")
                .try_exists()?
                .then(|| read("post.fst"))
                .transpose()?,
        })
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
        for ch in chunk.chars() {
            // Trim only at utterance boundaries, never at chunk boundaries.
            if ch.is_whitespace() {
                if self.started {
                    self.whitespace.push(ch);
                }
                continue;
            }
            self.started = true;
            if !self.whitespace.is_empty() {
                let mut spaces = std::mem::take(&mut self.whitespace);
                for b in spaces.bytes() {
                    self.advance(b)?;
                }
                spaces.clear();
                self.whitespace = spaces;
            }
            for b in ch.encode_utf8(&mut [0; 4]).bytes() {
                self.advance(b)?;
            }
        }
        self.take_output()
    }

    /// Select the best final paths, flush the last token and consume the stream.
    pub fn finish(mut self) -> Result<String> {
        if self.started {
            self.advance(0)?;
            if !std::str::from_utf8(&self.tagged)?.trim().is_empty() {
                return Err(Error::IncompleteToken);
            }
        }
        if self.spoken
            && self
                .post
                .as_mut()
                .is_some_and(|post| !post.step(0, &mut self.output))
        {
            return Err(Error::Postprocessing);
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

    fn advance(&mut self, b: u8) -> Result<()> {
        let old = self.tagged.len();
        if !self.classifier.step(b, &mut self.tagged) {
            return Err(Error::NoClassification);
        }
        if !self.tagged[old..].contains(&b'}') {
            return Ok(());
        }
        // An emission can close a nested field or several tokens, and may
        // include the first bytes of a multibyte character in the next token.
        while let Some(end) = self.tagged.iter().rposition(|&x| x == b'}') {
            let t = std::str::from_utf8(&self.tagged[..=end])?;
            let mut rest = t
                .trim_start()
                .strip_prefix("tokens {")
                .ok_or(Error::InvalidToken("missing token wrapper"))?;
            let options = match token::record(&mut rest) {
                Ok((_, options)) => options,
                Err(Error::IncompleteToken) => break,
                Err(e) => return Err(e),
            };
            let used = t.len() - rest.len();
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
            self.tagged.drain(..used);
            for word in spoken.split(' ').filter(|s| !s.is_empty()) {
                let space = self.spoken.then_some(b' ');
                let bytes = space.into_iter().chain(word.bytes());
                if let Some(post) = &mut self.post {
                    for byte in bytes {
                        if !post.step(byte, &mut self.output) {
                            return Err(Error::Postprocessing);
                        }
                    }
                } else {
                    self.output.extend(bytes);
                }
                self.spoken = true;
            }
        }
        Ok(())
    }
}

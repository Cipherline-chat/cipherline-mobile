//! Message formatting, ported from desktop `utils/formatting/*` (staging 105af76b): the parser,
//! plain-text forms, code highlighting, masked-link safety, the composer's edits, and what the
//! composer sends. Test vectors in `test-vectors/formatting-*.json` are desktop's own answers.
pub mod markdown;
pub mod plain;
pub mod highlight;
pub mod link_safety;
pub mod compose;
pub mod wire;
pub mod style;
pub mod render;
#[cfg(test)]
mod tests;

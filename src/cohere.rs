//! Cohere Transcribe 2.0 through the separately installed `cohere-metal` command,
//! which runs the model on the GPU of an Apple Silicon Mac.
use crate::error::{Error, Result};
use crate::transcript::Segment;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub const MODEL: &str = "cohere-transcribe-2.0";

/// The model's languages that `cohere-metal` can time word by word. Chinese and
/// Japanese are transcribed without word times, so they cannot become segments.
pub const LANGUAGES: &[&str] = &[
    "ar", "de", "el", "en", "es", "fr", "it", "ko", "nl", "pl", "pt", "vi",
];

const BINARY: &str = "cohere-metal";
const MODEL_ID: &str = "CohereLabs/cohere-transcribe-2.0";
const SETUP: &str = "see \"Cohere Transcribe\" in the tscribe README";

/// A segment ends at a sentence end, at a pause, or before it outgrows two
/// subtitle lines.
const PAUSE_S: f64 = 1.0;
const MAX_SEGMENT_S: f64 = 7.0;
const MAX_SEGMENT_CHARS: usize = 84;

/// An installed `cohere-metal` and its exported model.
#[derive(Debug)]
pub struct Engine {
    binary: PathBuf,
    model_dir: PathBuf,
}

pub fn check_language(language: &str) -> Result<()> {
    if LANGUAGES.contains(&language) {
        return Ok(());
    }
    Err(Error::BadArg(format!(
        "{MODEL} does not support language {language:?} (available: {})",
        LANGUAGES.join(", ")
    )))
}

/// The installed command, or `None`. For `doctor`.
pub fn locate() -> Option<PathBuf> {
    which::which(BINARY).ok()
}

/// Where the exported model is expected: `COHERE_METAL_DIR`, or the folder the
/// `cohere-metal` README exports this model to.
pub fn model_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("COHERE_METAL_DIR").filter(|dir| !dir.is_empty()) {
        return dir.into();
    }
    directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .unwrap_or_default()
        .join(".cache/cohere-metal/full-q8q4")
}

impl Engine {
    /// Find the command and check the exported model, without loading either.
    pub fn discover() -> Result<Self> {
        let binary = locate().ok_or_else(|| Error::MissingDep {
            name: BINARY.into(),
            hint: format!("Apple Silicon Macs only; {SETUP}"),
        })?;
        let model_dir = model_dir();
        check_model(&model_dir)?;
        Ok(Self { binary, model_dir })
    }

    pub async fn transcribe(&self, wav: &Path, language: &str) -> Result<Vec<Segment>> {
        let output = Command::new(&self.binary)
            .args(["transcribe", "--timestamps", "--language", language])
            .arg(wav)
            .env("COHERE_METAL_DIR", &self.model_dir)
            // Selects a different, smaller model that has no word times.
            .env_remove("COHERE_METAL_COMPACT")
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| Error::Transcribe(format!("run {}: {e}", self.binary.display())))?;
        if !output.status.success() {
            return Err(Error::Transcribe(format!(
                "{BINARY} ended with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let transcript: Transcript = serde_json::from_slice(&output.stdout)
            .map_err(|e| Error::Transcribe(format!("read {BINARY} output: {e}")))?;
        segments(&transcript)
    }
}

/// Reject a missing or different export, so a transcript is never cached under
/// the name of a model that did not write it.
fn check_model(dir: &Path) -> Result<()> {
    #[derive(Deserialize)]
    struct Index {
        config: Config,
    }
    #[derive(Deserialize)]
    struct Config {
        model: String,
        align: Option<serde_json::Value>,
    }
    let path = dir.join("index.json");
    let data = std::fs::read(&path).map_err(|e| {
        Error::ModelMissing(format!(
            "{MODEL} not found: {}: {e} ({SETUP})",
            path.display()
        ))
    })?;
    let config = serde_json::from_slice::<Index>(&data)
        .map_err(|e| Error::ModelMissing(format!("{}: {e} ({SETUP})", path.display())))?
        .config;
    if config.model != MODEL_ID {
        return Err(Error::ModelMissing(format!(
            "{} holds {}, not {MODEL_ID} ({SETUP})",
            dir.display(),
            config.model
        )));
    }
    if config.align.is_none() {
        return Err(Error::ModelMissing(format!(
            "the model in {} was exported without word times ({SETUP})",
            dir.display()
        )));
    }
    for file in ["weights.bin", "alignment.json"] {
        if !dir.join(file).is_file() {
            return Err(Error::ModelMissing(format!(
                "the model in {} has no {file} ({SETUP})",
                dir.display()
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct Transcript {
    text: String,
    words: Vec<Word>,
}

#[derive(Debug, Deserialize)]
struct Word {
    text: String,
    start: f64,
    end: f64,
}

/// Group the transcript into segments. `text` decides what was said and `words`
/// when. `cohere-metal` times the NFKC form of each word and leaves out lone
/// punctuation, which stays with the word before it. When a passage could not be
/// aligned its words are missing too, without a sign of where, so any other word
/// without a time is an error instead of a guess.
fn segments(transcript: &Transcript) -> Result<Vec<Segment>> {
    let mut timed = transcript.words.iter().peekable();
    let mut out: Vec<Segment> = Vec::new();
    let mut leading = String::new();
    for token in transcript.text.split_whitespace() {
        let mut span: Option<(f64, f64)> = None;
        // Normalizing can put a space inside a word, and `cohere-metal` drops a
        // combining mark together with the space it follows.
        for part in token.nfkc().collect::<String>().split_whitespace() {
            let part = part.trim_start_matches(is_combining_mark);
            if let Some(word) = timed.next_if(|w| w.text == part) {
                check_time(word)?;
                span = Some(match span {
                    Some((start, end)) => (start, end.max(word.end)),
                    None => (word.start, word.end),
                });
            } else if part.chars().any(char::is_alphanumeric) {
                return Err(Error::Transcribe(format!(
                    "{BINARY} could not time {token:?}; try a Whisper model"
                )));
            }
        }
        match (out.last_mut(), span) {
            (Some(segment), None) => push_word(&mut segment.text, token),
            (None, None) => push_word(&mut leading, token),
            (Some(segment), Some(span)) if !starts_segment(segment, token, span) => {
                push_word(&mut segment.text, token);
                segment.end = segment.end.max(span.1);
            }
            (_, Some((start, end))) => {
                let mut text = std::mem::take(&mut leading);
                push_word(&mut text, token);
                out.push(Segment { start, end, text });
            }
        }
    }
    if let Some(word) = timed.next() {
        return Err(Error::Transcribe(format!(
            "{BINARY} timed a word that is not in its transcript: {:?}",
            word.text
        )));
    }
    Ok(out)
}

fn check_time(word: &Word) -> Result<()> {
    if word.start >= 0.0 && word.end >= word.start && word.end.is_finite() {
        return Ok(());
    }
    Err(Error::Transcribe(format!(
        "{BINARY} gave an invalid time for {:?}: {} to {}",
        word.text, word.start, word.end
    )))
}

fn starts_segment(segment: &Segment, next: &str, (start, end): (f64, f64)) -> bool {
    segment.text.ends_with(['.', '?', '!'])
        || start - segment.end >= PAUSE_S
        || end - segment.start > MAX_SEGMENT_S
        || segment.text.chars().count() + 1 + next.chars().count() > MAX_SEGMENT_CHARS
}

fn push_word(text: &mut String, word: &str) {
    if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(word);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(text: &str, words: &[(&str, f64, f64)]) -> Transcript {
        Transcript {
            text: text.into(),
            words: words
                .iter()
                .map(|&(text, start, end)| Word {
                    text: text.into(),
                    start,
                    end,
                })
                .collect(),
        }
    }

    fn texts(segments: &[Segment]) -> Vec<&str> {
        segments.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn splits_at_sentence_ends_and_pauses() {
        let s = segments(&transcript(
            "Goed zo. En dan verder",
            &[
                ("Goed", 0.2, 0.5),
                ("zo.", 0.5, 0.8),
                ("En", 0.9, 1.0),
                ("dan", 1.99, 2.2),
                ("verder", 3.2, 3.6),
            ],
        ))
        .unwrap();
        assert_eq!(texts(&s), ["Goed zo.", "En dan", "verder"]);
        assert_eq!((s[1].start, s[1].end), (0.9, 2.2));
    }

    #[test]
    fn long_sentences_split_by_length_and_by_duration() {
        let word = "a".repeat(41);
        let text = [word.as_str(); 3].join(" ");
        let by_length = segments(&transcript(
            &text,
            &[(&word, 0.0, 0.1), (&word, 0.1, 0.2), (&word, 0.2, 0.3)],
        ))
        .unwrap();
        assert_eq!(by_length.len(), 2);
        let by_duration = segments(&transcript(
            "een twee drie",
            &[("een", 0.0, 3.0), ("twee", 3.0, 7.0), ("drie", 7.0, 7.1)],
        ))
        .unwrap();
        assert_eq!(texts(&by_duration), ["een twee", "drie"]);
    }

    #[test]
    fn lone_punctuation_stays_with_the_words_around_it() {
        let s = segments(&transcript(
            "- Ja - echt waar.",
            &[("Ja", 0.5, 0.7), ("echt", 0.8, 1.0), ("waar.", 1.0, 1.4)],
        ))
        .unwrap();
        assert_eq!(texts(&s), ["- Ja - echt waar."]);
        assert_eq!((s[0].start, s[0].end), (0.5, 1.4));
    }

    #[test]
    fn words_keep_their_spelling_when_the_timed_form_is_normalized() {
        let s = segments(&transcript(
            "Wacht\u{2026} 10 m\u{b2} a\u{b4}b",
            &[
                ("Wacht...", 0.0, 0.4),
                ("10", 0.5, 0.7),
                ("m2", 0.7, 0.9),
                ("a", 1.0, 1.1),
                ("b", 1.1, 1.3),
            ],
        ))
        .unwrap();
        assert_eq!(texts(&s), ["Wacht\u{2026} 10 m\u{b2} a\u{b4}b"]);
        assert_eq!((s[0].start, s[0].end), (0.0, 1.3));
    }

    #[test]
    fn silence_is_an_empty_transcript() {
        assert!(segments(&transcript("", &[])).unwrap().is_empty());
    }

    #[test]
    fn output_that_cannot_be_timed_is_an_error() {
        for t in [
            transcript("Hallo daar", &[]),
            transcript("Hallo. Goede morgen", &[("Hallo.", 0.0, 0.4)]),
            transcript("Hallo", &[("Hallo", 0.0, 0.4), ("daar", 0.4, 0.8)]),
            transcript("Hallo", &[("Hallo", 1.0, 0.4)]),
            transcript("Hallo", &[("Hallo", -0.1, 0.4)]),
        ] {
            assert!(matches!(segments(&t), Err(Error::Transcribe(_))), "{t:?}");
        }
    }

    #[test]
    fn only_a_timed_export_of_this_model_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("index.json");
        std::fs::write(dir.path().join("alignment.json"), "{}").unwrap();
        std::fs::write(dir.path().join("weights.bin"), "w").unwrap();
        assert!(matches!(
            check_model(dir.path()),
            Err(Error::ModelMissing(_))
        ));
        for (config, accepted) in [
            (
                r#"{"model":"CohereLabs/cohere-transcribe-2.0","align":{}}"#,
                true,
            ),
            (r#"{"model":"CohereLabs/cohere-transcribe-2.0"}"#, false),
            (
                r#"{"model":"CohereLabs/cohere-transcribe-2.0-nano","align":{}}"#,
                false,
            ),
        ] {
            std::fs::write(&index, format!(r#"{{"config":{config}}}"#)).unwrap();
            assert_eq!(check_model(dir.path()).is_ok(), accepted, "{config}");
        }
        std::fs::write(
            &index,
            format!(r#"{{"config":{{"model":"{MODEL_ID}","align":{{}}}}}}"#),
        )
        .unwrap();
        check_model(dir.path()).unwrap();
        std::fs::remove_file(dir.path().join("weights.bin")).unwrap();
        assert!(matches!(
            check_model(dir.path()),
            Err(Error::ModelMissing(_))
        ));
    }

    #[test]
    fn languages_without_word_times_are_rejected() {
        assert!(check_language("nl").is_ok());
        for language in ["ja", "zh", "sv"] {
            assert!(matches!(check_language(language), Err(Error::BadArg(_))));
        }
    }
}

//! `-m cohere-transcribe-2.0` through the real command line, with stand-ins for
//! yt-dlp, ffmpeg and cohere-metal that record how they were called.
#![cfg(unix)]
use assert_cmd::Command;
use predicates::prelude::*;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const URL: &str = "https://example.com/audio.wav";
const MODEL: &str = "cohere-transcribe-2.0";
const TIMED: &str = r#"echo '{"text":"Hallo daar. Tot - ziens","words":[
{"text":"Hallo","start":0.16,"end":0.5},{"text":"daar.","start":0.5,"end":1.04},
{"text":"Tot","start":1.2,"end":1.4},{"text":"ziens","start":1.5,"end":2.0}]}'"#;

struct Setup(tempfile::TempDir);

impl Setup {
    fn new(cohere_metal: &str) -> Self {
        let setup = Self(tempfile::tempdir().unwrap());
        // -J is the probe; the other call downloads to the -o template.
        setup.script(
            "yt-dlp",
            r#"case "$*" in
-J*) echo '{"title":"T","duration":2,"webpage_url":"https://example.com/audio.wav","acodec":"pcm"}' ;;
*) while [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; shift; done
   out=$(echo "$out" | sed 's/%(ext)s/mp3/'); echo audio > "$out"; echo "$out" ;;
esac"#,
        );
        setup.script("ffmpeg", r#"for out; do :; done; echo wav > "$out""#);
        setup.script("cohere-metal", cohere_metal);
        std::fs::create_dir(setup.path().join("model")).unwrap();
        for file in ["weights.bin", "alignment.json"] {
            std::fs::write(setup.path().join("model").join(file), "").unwrap();
        }
        setup.export("CohereLabs/cohere-transcribe-2.0");
        setup
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn export(&self, model: &str) {
        std::fs::write(
            self.path().join("model/index.json"),
            format!(r#"{{"config":{{"model":"{model}","align":{{}}}}}}"#),
        )
        .unwrap();
    }

    fn script(&self, name: &str, body: &str) {
        let bin = self.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let file = bin.join(name);
        std::fs::write(
            &file,
            format!(
                "#!/bin/sh\necho \"{name} $* dir=$COHERE_METAL_DIR compact=$COHERE_METAL_COMPACT\" >> \"$TRACE\"\n{body}\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn run(&self, args: &[&str]) -> assert_cmd::assert::Assert {
        let path = format!("{}:/usr/bin:/bin", self.path().join("bin").display());
        Command::cargo_bin("tscribe")
            .unwrap()
            .env("PATH", path)
            .env("TRACE", self.path().join("trace"))
            .env("TSCRIBE_CACHE_DIR", self.path().join("cache"))
            .env("COHERE_METAL_DIR", self.path().join("model"))
            .env("COHERE_METAL_COMPACT", "unwanted")
            .args([URL, "-q"])
            .args(args)
            .assert()
    }

    fn trace(&self) -> String {
        std::fs::read_to_string(self.path().join("trace")).unwrap_or_default()
    }
}

#[test]
fn transcribes_with_word_times_and_caches_the_result() {
    let setup = Setup::new(TIMED);
    let srt = "1\n00:00:00,160 --> 00:00:01,040\nHallo daar.\n\n\
               2\n00:00:01,200 --> 00:00:02,000\nTot - ziens\n\n";
    let args = ["-m", MODEL, "-l", "nl", "-f", "srt"];
    setup.run(&args).success().stdout(srt);
    let trace = setup.trace();
    let call = trace.lines().last().unwrap();
    assert!(
        call.starts_with("cohere-metal transcribe --timestamps --language nl /"),
        "{call}"
    );
    assert!(
        call.ends_with(&format!(
            "dir={} compact=",
            setup.path().join("model").display()
        )),
        "{call}"
    );

    setup.run(&args).success().stdout(srt);
    assert_eq!(setup.trace(), trace, "a cache hit must not run anything");
}

#[test]
fn a_failing_engine_reports_its_message_and_caches_nothing() {
    let setup = Setup::new("echo 'no Metal device' >&2; exit 1");
    for _ in 0..2 {
        setup
            .run(&["-m", MODEL, "-l", "nl"])
            .code(4)
            .stderr(predicate::str::contains("no Metal device"));
    }
    assert_eq!(setup.trace().matches("cohere-metal transcribe").count(), 2);
}

#[test]
fn setup_problems_are_reported_before_the_media_is_fetched() {
    let setup = Setup::new(TIMED);
    setup.run(&["-m", MODEL, "-l", "ja"]).code(2);
    setup.export("CohereLabs/cohere-transcribe-2.0-nano");
    setup
        .run(&["-m", MODEL, "-l", "nl"])
        .code(6)
        .stderr(predicate::str::contains("2.0-nano"));
    std::fs::remove_file(setup.path().join("bin/cohere-metal")).unwrap();
    setup
        .run(&["-m", MODEL, "-l", "nl"])
        .code(5)
        .stderr(predicate::str::contains("cohere-metal"));
    assert_eq!(setup.trace(), "");
}

#[test]
fn an_empty_model_folder_variable_means_the_default_folder() {
    // cohere-metal ignores an empty variable too, and would load another model.
    let setup = Setup::new(TIMED);
    let path = format!("{}:/usr/bin:/bin", setup.path().join("bin").display());
    Command::cargo_bin("tscribe")
        .unwrap()
        .current_dir(setup.path().join("model"))
        .env("PATH", path)
        .env("HOME", setup.path())
        .env("TSCRIBE_CACHE_DIR", setup.path().join("cache"))
        .env("COHERE_METAL_DIR", "")
        .args([URL, "-q", "-m", MODEL, "-l", "nl"])
        .assert()
        .code(6)
        .stderr(predicate::str::contains(".cache/cohere-metal/full-q8q4"));
}

#[test]
fn an_unknown_model_lists_every_choice_for_transcription() {
    Setup::new(TIMED)
        .run(&["-m", "typo"])
        .code(2)
        .stderr(predicate::str::contains("large-v3").and(predicate::str::contains(MODEL)));
}

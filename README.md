# tscribe

[![crates.io](https://img.shields.io/crates/v/tscribe.svg)](https://crates.io/crates/tscribe)
[![CI](https://github.com/rvben/tscribe/actions/workflows/ci.yml/badge.svg)](https://github.com/rvben/tscribe/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

> Transcribe any video/audio URL into agent-friendly markdown.

**Agent-friendly** means: structured YAML frontmatter, stable exit codes so
scripts can branch on failure mode, and a content-addressed cache so retries
cost nothing. Everything runs locally after the first model download — no API
keys, no cloud calls.

After checking the media URL, model preparation runs alongside audio download
and conversion. Transcription starts when both are ready. Cache hits skip this
preparation, and `--no-download` still fails before fetching audio if the model
is missing. Failed preparation cancels the other branch and removes partial
model downloads.

`tscribe` shells out to [yt-dlp](https://github.com/yt-dlp/yt-dlp) for
downloading, [ffmpeg](https://ffmpeg.org/) for audio conversion, and embeds
[whisper.cpp](https://github.com/ggerganov/whisper.cpp) (via
[`whisper-rs`](https://crates.io/crates/whisper-rs)) for transcription.

## What it looks like

```
$ tscribe https://www.youtube.com/watch?v=dQw4w9WgXcQ
✓ Media: "Never Gonna Give You Up (Official Video)" — Rick Astley (3m33s)
✓ Model ready: small.en
✓ Audio downloaded
✓ Audio converted
✓ Transcribed 16 segments
---
source: "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
title: "Never Gonna Give You Up (Official Video)"
...
---

# Never Gonna Give You Up (Official Video)

Never gonna give you up, never gonna let you down...

✓ Done (0m42s)
```

Re-running the same URL is instant:

```
$ tscribe https://www.youtube.com/watch?v=dQw4w9WgXcQ
⚡ Cache hit: "Never Gonna Give You Up (Official Video)" — Rick Astley (3m33s)
...
```

## Install

### macOS / Linux (Homebrew)

```sh
brew install rvben/tap/tscribe
```

This pulls in `yt-dlp` and `ffmpeg` automatically.

### Cargo

```sh
cargo install tscribe
```

You'll need `yt-dlp` and `ffmpeg` separately.

### Prebuilt binaries

Grab the latest from [Releases](https://github.com/rvben/tscribe/releases).

## Quickstart

> **Heads-up:** first run downloads the default `small.en` model (~466 MB,
> roughly 30-60s on a good connection) into your cache dir. Other languages
> use `large-v3-turbo` (~1.6 GB). Every run after
> that uses the cached model — and cached transcripts come back instantly.

```sh
# Transcribe an X (Twitter) video
tscribe https://x.com/user/status/123456789

# Save to a file
tscribe https://youtu.be/dQw4w9WgXcQ -o talk.md

# Different language
tscribe --lang nl https://podcast.example.com/episode-12.mp3

# Different format
tscribe --format json https://x.com/.../123 | jq '.transcription.segments[0]'

# Diagnose installation
tscribe doctor
```

## Output

By default, `tscribe` outputs markdown with YAML frontmatter:

```markdown
---
source: "https://x.com/..."
title: "Talk Title"
author: "@speaker"
site: "x.com"
duration: "00:55:40"
language: "en"
model: "small.en"
transcribed_at: 2026-04-20T21:30:00Z
tscribe_version: "0.2.0"
---

# Talk Title

Transcript paragraphs here...
```

Every string is double-quoted so a colon, dash, or hash in the title can't
corrupt the frontmatter — parse it with any YAML library and it round-trips.

Other formats: `txt`, `json`, `srt`, `vtt`.

## Models

| Model | Size | Notes |
|---|---|---|
| `tiny.en` | 39 MB | Fastest |
| `base.en` | 142 MB | Good quality |
| `small.en` | 466 MB | **Default** |
| `medium.en` | 1.4 GB | Excellent |
| `small` | 466 MB | Multilingual, smallest |
| `large-v3-turbo` | 1.6 GB | Multilingual, **default** for `--lang` ≠ `en` |
| `large-v3` | 2.9 GB | Multilingual, largest |

Pre-download: `tscribe models download <name>`.
List: `tscribe models list`.

## Cache

Transcripts are cached at:

- macOS: `~/Library/Caches/tscribe/transcripts/`
- Linux: `~/.cache/tscribe/transcripts/`

Override with `TSCRIBE_CACHE_DIR`. Clear with `tscribe cache clear`.

Re-running on a previously-transcribed URL is instant.

Use `--no-cache` to transcribe without reading, writing, or initializing the
transcript cache. Use `--refresh` to transcribe again and save the result.
These flags are mutually exclusive.

## Upgrading Rust callers to v0.3.0

Public timestamp fields on `Metadata`, `Transcription`, `Probed`, and
`IndexEntry` use `jiff::Timestamp` in place of `chrono::DateTime<chrono::Utc>`.
`uploaded_at` remains optional. If your code names or constructs these types,
add `jiff = "1"` and update the field types. Parse an RFC 3339 string with
`let timestamp: jiff::Timestamp = "2026-04-20T21:30:00Z".parse()?;` and get
whole Unix seconds with `timestamp.as_second()`.

Transcript JSON and the cache still use schema version 1 with RFC 3339
timestamps. Existing v0.2.5 caches can be reused.

## Subcommands

```
tscribe <URL>             Transcribe (primary mode)
tscribe cache list        Show cached transcripts
tscribe cache clear       Nuke cache
tscribe cache path        Print cache directory
tscribe models list       Show downloaded models
tscribe models download   Pre-download a model
tscribe models clear      Remove all models
tscribe doctor            Check yt-dlp, ffmpeg, models
tscribe completions <shell>  Generate shell completions
```

## Exit codes

```
0   Success
1   Generic error
2   Bad URL / unsupported site
3   Download failed (yt-dlp)
4   Transcription failed
5   Missing system dep
6   Model download failed
130 Interrupted
```

## Backend adoption policy

Review the exact SDK and model licenses before adopting a transcription backend
or changing the default. Check redistribution, commercial use, attribution,
mandatory telemetry or activation, usage limits, and restrictions on outputs.
Prefer permissively licensed backends without compulsory reporting. Benchmark
results alone do not establish suitability, and a helper process does not remove
license obligations.

Voz was evaluated on 2026-11-16 and is intentionally excluded from the main
branch despite its speed and Dutch accuracy gains. Its source-available terms,
compulsory reporting, redistribution restrictions, and differing license-version
references require an explicit licensing decision before any future adoption.
The experimental integration must not be merged as a routine performance upgrade.
Whisper remains the default and supported backend.

## License

`tscribe` is released under the [MIT License](LICENSE). Third-party dependencies
are covered by their own licenses; a full `THIRD_PARTY_LICENSES.md` manifest is
generated via `cargo-about` and bundled into each release tarball. Regenerate
locally with `make licenses`.

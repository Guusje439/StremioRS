use anyhow::{Context, Result};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleCue {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
}

/// Downloads and parses an online SRT or WebVTT subtitle file from a Stremio subtitle addon URL.
pub async fn fetch_subtitle_cues(url: &str) -> Result<Vec<SubtitleCue>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("StremioRS/0.1")
        .build()
        .context("failed to build subtitle HTTP client")?;
    let body = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to fetch subtitle: {url}"))?
        .error_for_status()
        .with_context(|| format!("subtitle server returned error for: {url}"))?
        .text()
        .await
        .context("failed to read subtitle text")?;
    Ok(parse_srt_or_vtt(&body))
}

/// Parses SubRip (`.srt`) or WebVTT (`.vtt`) subtitle text into sorted cues with plain display text.
pub fn parse_srt_or_vtt(input: &str) -> Vec<SubtitleCue> {
    let cleaned = input.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    let lines: Vec<&str> = cleaned.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i].trim();
        if let Some((start_secs, end_secs)) = parse_timing_line(line) {
            i += 1;
            let mut text_lines = Vec::new();
            while i < lines.len() {
                let raw = lines[i];
                if raw.trim().is_empty() {
                    break;
                }
                let stripped = strip_markup(raw);
                if !stripped.is_empty() {
                    text_lines.push(stripped);
                }
                i += 1;
            }
            if !text_lines.is_empty() && end_secs > start_secs {
                cues.push(SubtitleCue {
                    start_secs,
                    end_secs,
                    text: text_lines.join("\n"),
                });
            }
        }
        i += 1;
    }

    cues.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
    cues
}

/// Returns the active subtitle text for `position_secs`, joining overlapping cues if present.
pub fn active_cue_text(cues: &[SubtitleCue], position_secs: f64) -> Option<String> {
    if cues.is_empty() || position_secs < 0.0 {
        return None;
    }
    let mut active = Vec::new();
    for cue in cues {
        if cue.start_secs > position_secs {
            break;
        }
        if position_secs <= cue.end_secs {
            active.push(cue.text.as_str());
        }
    }
    if active.is_empty() {
        None
    } else {
        Some(active.join("\n"))
    }
}

fn parse_timing_line(line: &str) -> Option<(f64, f64)> {
    let (lhs, rhs) = line.split_once("-->")?;
    let start = parse_timestamp(lhs.trim())?;
    let end_token = rhs.split_whitespace().next()?;
    let end = parse_timestamp(end_token)?;
    Some((start, end))
}

fn parse_timestamp(raw: &str) -> Option<f64> {
    let normalized = raw.trim().replace(',', ".");
    let parts: Vec<&str> = normalized.split(':').collect();
    match parts.as_slice() {
        [hh, mm, ss] => {
            let h: f64 = hh.parse().ok()?;
            let m: f64 = mm.parse().ok()?;
            let s: f64 = ss.parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + s)
        }
        [mm, ss] => {
            let m: f64 = mm.parse().ok()?;
            let s: f64 = ss.parse().ok()?;
            Some(m * 60.0 + s)
        }
        _ => None,
    }
}

fn strip_markup(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_angle = false;
    let mut in_brace = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_angle = true,
            '>' if in_angle => in_angle = false,
            '{' => in_brace = true,
            '}' if in_brace => in_brace = false,
            _ if !in_angle && !in_brace => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_and_strips_tags() {
        let srt = concat!(
            "\u{feff}1\r\n",
            "00:00:01,500 --> 00:00:04,250\r\n",
            "<i>Hello</i> {\\an8}Arrakis!\r\n",
            "Second line\r\n\r\n",
            "2\r\n",
            "00:01:02,000 --> 00:01:05,500\r\n",
            "The spice &amp; flow.\r\n",
        );
        let cues = parse_srt_or_vtt(srt);
        assert_eq!(cues.len(), 2);
        assert!((cues[0].start_secs - 1.5).abs() < 0.001);
        assert!((cues[0].end_secs - 4.25).abs() < 0.001);
        assert_eq!(cues[0].text, "Hello Arrakis!\nSecond line");
        assert_eq!(cues[1].text, "The spice & flow.");
        assert_eq!(
            active_cue_text(&cues, 2.0).as_deref(),
            Some("Hello Arrakis!\nSecond line")
        );
        assert_eq!(active_cue_text(&cues, 5.0), None);
    }

    #[test]
    fn parses_webvtt_short_timestamps() {
        let vtt = "WEBVTT\n\n00:10.000 --> 00:12.500 align:center\nWelcome to Dune.\n";
        let cues = parse_srt_or_vtt(vtt);
        assert_eq!(cues.len(), 1);
        assert!((cues[0].start_secs - 10.0).abs() < 0.001);
        assert!((cues[0].end_secs - 12.5).abs() < 0.001);
        assert_eq!(
            active_cue_text(&cues, 11.0).as_deref(),
            Some("Welcome to Dune.")
        );
    }
}

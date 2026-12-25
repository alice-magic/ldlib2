//! `Captions` — what is said during a take, in one or more languages, and the WebVTT that players read.

use std::collections::BTreeMap;

struct Cue {
    start: f64,
    /// `None` while it is showing.
    end: Option<f64>,
    text: String,
}

/// `Captions`. Times are seconds of video.
#[derive(Default)]
pub struct Captions(BTreeMap<String, Vec<Cue>>);

impl Captions {
    /// Ends what is showing in that language and shows this, unless it is empty.
    pub fn caption(&mut self, language: &str, text: &str, seconds: f64) {
        let cues = self.0.entry(language.to_owned()).or_default();
        if let Some(last) = cues.last_mut() {
            last.end.get_or_insert(seconds);
        }
        if !text.is_empty() {
            cues.push(Cue {
                start: seconds,
                end: None,
                text: text.to_owned(),
            });
        }
    }

    /// What is showing in that language.
    pub fn showing(&self, language: &str) -> Option<&str> {
        let last = self.0.get(language)?.last()?;
        last.end.is_none().then_some(&*last.text)
    }

    /// `toVtt` — a document for every language in which something was ever on screen. What is still showing
    /// goes at `end`, and what was replaced as soon as it came is left out.
    pub fn to_vtt(&self, end: f64) -> BTreeMap<String, String> {
        let mut documents = BTreeMap::new();
        for (language, cues) in &self.0 {
            let mut lines = String::new();
            for cue in cues {
                let stop = cue.end.unwrap_or(end);
                if stop > cue.start {
                    let (start, stop) = (timestamp(cue.start), timestamp(stop));
                    lines += &format!("\n{start} --> {stop}\n{}\n", escape(&cue.text));
                }
            }
            if !lines.is_empty() {
                documents.insert(language.clone(), format!("WEBVTT\n{lines}"));
            }
        }
        documents
    }
}

/// A blank line ends a cue, and three characters are markup in one.
fn escape(text: &str) -> String {
    let lines = text.lines().filter(|line| !line.is_empty());
    let text = lines.collect::<Vec<_>>().join("\n");
    let text = text.trim().replace('&', "&amp;");
    text.replace('<', "&lt;").replace('>', "&gt;")
}

fn timestamp(seconds: f64) -> String {
    // A negative one is zero, for that is what the cast makes of it.
    let millis = (seconds * 1000.0).round() as u64;
    let (hours, minutes) = (millis / 3_600_000, millis / 60_000 % 60);
    format!(
        "{hours:02}:{minutes:02}:{:02}.{:03}",
        millis / 1000 % 60,
        millis % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caption_lasts_until_the_next_one_in_its_language() {
        let mut captions = Captions::default();
        assert!(captions.to_vtt(9.0).is_empty());
        captions.caption("en", "One", 0.0);
        captions.caption("zh", "一", 0.5);
        captions.caption("en", "Two <b> & more\r\n\r\nlines", 1.25);
        assert_eq!(captions.showing("zh"), Some("一"));
        captions.caption("en", "", 2.0);
        assert_eq!(captions.showing("en"), None);
        let documents = captions.to_vtt(3661.0);
        assert_eq!(
            documents["en"],
            "WEBVTT\n\n00:00:00.000 --> 00:00:01.250\nOne\n\
             \n00:00:01.250 --> 00:00:02.000\nTwo &lt;b&gt; &amp; more\nlines\n"
        );
        assert!(documents["zh"].contains("00:00:00.500 --> 01:01:01.000"));
    }

    #[test]
    fn one_that_was_never_seen_is_left_out() {
        let mut captions = Captions::default();
        captions.caption("en", "gone", 1.0);
        captions.caption("en", "", 1.0);
        captions.caption("de", "", 1.0);
        assert!(captions.to_vtt(2.0).is_empty());
    }
}

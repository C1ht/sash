// SPDX-License-Identifier: Apache-2.0

use super::*;

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

#[test]
fn times_in_every_spelling() {
    assert_eq!(time("00:00:01,500"), Some(ms(1500)));
    assert_eq!(time("01:02:03.456"), Some(ms(3_723_456)));
    assert_eq!(time("02:03.4"), Some(ms(123_400)));
    assert_eq!(time("0:00:05.25"), Some(ms(5250)));
    assert_eq!(time(" 00:00:07 "), Some(ms(7000)));
    for bad in [
        "",
        "1",
        "a:b",
        "00:61:00,000",
        "00:00:60,000",
        "1:2:3:4",
        "00:00:01,x",
        "-1:00",
    ] {
        assert_eq!(time(bad), None, "{bad:?}");
    }
}

#[test]
fn subrip_reads_with_styling_taken_out() {
    let srt = "1\r\n00:00:01,000 --> 00:00:03,000\r\n<i>Hello</i> &amp; <font color=\"red\">welcome</font>\r\n\r\n\
               2\n00:00:02,500 --> 00:00:04,000\n{\\an8}Top line\nsecond line\n\n\
               3\n00:00:09,000 --> 00:00:08,000\nbackwards\n\n\
               4\nnot a time --> either\nskipped\n";
    let cues = parse(Format::Srt, srt);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].text, "Hello & welcome");
    assert_eq!((cues[0].start, cues[0].end), (ms(1000), ms(3000)));
    assert_eq!(cues[1].text, "Top line\nsecond line");
}

#[test]
fn webvtt_reads_and_skips_its_blocks() {
    let vtt = "WEBVTT - a title\n\nNOTE this is a note\n--> with an arrow\n\nSTYLE\n::cue { color: red }\n\n\
               intro\n00:01.000 --> 00:02.500 align:start position:10%\n<v Roger>Hi <c.loud>there</c><00:01.500> you\n\n\
               00:00:03.000 --> 00:00:04.000\n&lt;b&gt; is not bold\n";
    let cues = parse(Format::Vtt, vtt);
    assert_eq!(cues.len(), 2, "{cues:?}");
    assert_eq!(cues[0].text, "Hi there you");
    assert_eq!((cues[0].start, cues[0].end), (ms(1000), ms(2500)));
    assert_eq!(cues[1].text, "<b> is not bold");
}

#[test]
fn substation_reads_its_dialogue_lines() {
    let ass = "[Script Info]\nTitle: x\n\n[V4+ Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n\
               [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
               Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\i1}Hello,{\\i0} world\\Nagain\n\
               Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100{\\p0}\n\
               Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,not shown\n\
               Dialogue: broken\n";
    let cues = parse(Format::Ass, ass);
    assert_eq!(cues.len(), 1, "{cues:?}");
    assert_eq!(cues[0].text, "Hello, world\nagain");
    assert_eq!((cues[0].start, cues[0].end), (ms(1000), ms(2500)));
}

#[test]
fn encodings() {
    assert_eq!(decode(b"\xEF\xBB\xBFplain"), "plain");
    assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
    assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
    // Not UTF-8: read as Latin-1, never refused.
    assert_eq!(decode(b"caf\xE9 \xF8l"), "caf\u{e9} \u{f8}l");
    let srt = b"1\n00:00:01,000 --> 00:00:02,000\nS\xF8ren\n";
    let cues = parse(Format::Srt, &decode(srt));
    assert_eq!(cues[0].text, "S\u{f8}ren");
}

#[test]
fn hostile_files_never_panic_and_stay_capped() {
    // Many cues: at most MAX_CUES.
    let mut srt = String::new();
    for i in 0..(MAX_CUES + 100) {
        srt.push_str(&format!("{i}\n00:00:01,000 --> 00:00:02,000\nx\n\n"));
    }
    assert_eq!(parse(Format::Srt, &srt).len(), MAX_CUES);
    // A huge cue: cut to MAX_CUE bytes and MAX_LINES lines.
    let long = format!(
        "1\n00:00:01,000 --> 00:00:02,000\n{}\n\n",
        "\u{e6}".repeat(10_000)
    );
    let cue = &parse(Format::Srt, &long)[0];
    assert!(cue.text.len() <= MAX_CUE);
    let lines = format!("1\n00:00:01,000 --> 00:00:02,000\n{}\n", "l\n".repeat(50));
    assert_eq!(
        parse(Format::Srt, &lines)[0].text.lines().count(),
        MAX_LINES
    );
    // A huge SubStation line full of brackets.
    let ass = format!(
        "[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,{}\n",
        "<{&".repeat(500_000)
    );
    let cues = parse(Format::Ass, &ass);
    assert!(cues.iter().all(|c| c.text.len() <= MAX_CUE));
    // Garbage of every kind.
    const ALPHABET: &[u8] = b"0123456789:,.-> \n\r<>{}&;\\NpDialogue[Events]Format";
    let mut seed = 7u64;
    for _ in 0..200 {
        let bytes: Vec<u8> = (0..2000)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ALPHABET[(seed >> 33) as usize % ALPHABET.len()]
            })
            .collect();
        let text = decode(&bytes);
        for f in [Format::Srt, Format::Vtt, Format::Ass] {
            for c in parse(f, &text) {
                assert!(c.end > c.start && c.text.len() <= MAX_CUE);
            }
        }
    }
    // Control characters are left out of the text.
    let cues = parse(
        Format::Srt,
        "1\n00:00:01,000 --> 00:00:02,000\na\u{1b}[31mb\u{7}\n",
    );
    assert_eq!(cues[0].text, "a[31mb");
}

#[test]
fn cue_timing() {
    let cues = vec![
        Cue {
            start: ms(1000),
            end: ms(3000),
            text: "one".into(),
        },
        Cue {
            start: ms(2000),
            end: ms(2500),
            text: "two".into(),
        },
        Cue {
            start: ms(5000),
            end: ms(6000),
            text: "three".into(),
        },
    ];
    assert_eq!(shown(&cues, ms(999)), None);
    assert_eq!(
        shown(&cues, ms(1000)).as_deref(),
        Some("one"),
        "the start counts"
    );
    assert_eq!(
        shown(&cues, ms(2200)).as_deref(),
        Some("one\ntwo"),
        "overlapping, oldest first"
    );
    assert_eq!(
        shown(&cues, ms(2500)).as_deref(),
        Some("one"),
        "the end does not"
    );
    assert_eq!(shown(&cues, ms(4000)), None);
    assert_eq!(shown(&cues, ms(5500)).as_deref(), Some("three"));
    assert_eq!(shown(&cues, ms(60_000)), None);
    // A stream's cues: kept sorted, no repeats, the oldest dropped.
    let mut live = Vec::new();
    for i in (0..(MAX_LIVE as u64 + 10)).rev() {
        keep(
            &mut live,
            Cue {
                start: ms(i * 100),
                end: ms(i * 100 + 50),
                text: "x".into(),
            },
        );
    }
    let again = live[5].clone();
    keep(&mut live, again);
    assert_eq!(live.len(), MAX_LIVE);
    assert!(live.windows(2).all(|w| w[0].start <= w[1].start));
    let cue = stream_cue(ms(100), None, b"<b>Bold</b> &amp; plain").unwrap();
    assert_eq!((cue.text.as_str(), cue.end), ("Bold & plain", ms(4100)));
    assert!(stream_cue(ms(0), Some(ms(10)), b"   ").is_none());
}

#[test]
fn sidecars_by_the_videos_stem() {
    let dir = std::env::temp_dir().join(format!("sash-gallery-subs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "clip.srt",
        "clip.en.vtt",
        "clip.Danish.ass",
        "clipper.srt",
        "other.srt",
        "clip.txt",
        "clip.mp4",
    ] {
        std::fs::write(dir.join(name), b"").unwrap();
    }
    std::fs::create_dir_all(dir.join("clip.fr.srt")).unwrap();
    let found = sidecars(&dir.join("clip.mp4"));
    let names: Vec<(String, Option<String>, Format)> = found
        .iter()
        .map(|s| {
            (
                s.path.file_name().unwrap().to_string_lossy().into_owned(),
                s.tag.clone(),
                s.format,
            )
        })
        .collect();
    assert_eq!(
        names,
        vec![
            ("clip.Danish.ass".into(), Some("Danish".into()), Format::Ass),
            ("clip.en.vtt".into(), Some("en".into()), Format::Vtt),
            ("clip.srt".into(), None, Format::Srt),
        ]
    );
    // Too large: not used.
    let big = dir.join("big.srt");
    std::fs::write(&big, vec![b'a'; MAX_FILE as usize + 1]).unwrap();
    assert_eq!(load(&big), None);
    std::fs::write(&big, "1\n00:00:01,000 --> 00:00:02,000\nok\n").unwrap();
    assert_eq!(load(&big).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn language_names() {
    assert_eq!(language_name("en").as_deref(), Some("English"));
    assert_eq!(language_name("dan").as_deref(), Some("Danish"));
    assert_eq!(language_name("ger").as_deref(), Some("German"));
    assert_eq!(language_name("pt-BR").as_deref(), Some("Portuguese"));
    assert_eq!(language_name("xyz").as_deref(), Some("XYZ"));
    assert_eq!(language_name("und"), None);
    assert_eq!(language_name("<script>"), None);
}

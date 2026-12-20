// SPDX-License-Identifier: Apache-2.0

//! Video through GStreamer, for real: a short video made at test time by a GStreamer
//! pipeline (videotestsrc, an encoder and a muxer from the plugins at hand, into a
//! temporary file) is opened, fitted, played, paused, sought and played to its end, by
//! the player and through Gallery's window; a file that is no video says so calmly;
//! and nothing of a file's name reaches the output, even with GStreamer's debug log
//! asked for in the environment. The owner's videos are never read. Where the needed
//! GStreamer elements are missing the tests say "skipped" with the reason.

mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use common::{Scratch, icons};
use gstreamer as gst;
use gstreamer::prelude::*;
use sash_gallery::{
    app::{GalleryApp, Places, Screen},
    library,
    video::{self, Audio, Note, Player, Trouble, Woke},
};
use sash_ui::{Input, Key, View};

/// The video made: 320 x 240 at 15 frames a second for 3 s.
const SIZE: (u32, u32) = (320, 240);
const SECONDS: u32 = 3;

/// Makes the test video at `path` (the extension is the muxer's); the element that is
/// missing when it cannot.
fn make_video(dir: &Path, stem: &str) -> Result<PathBuf, String> {
    if !video::init() {
        return Err("GStreamer does not start".into());
    }
    let choices = [
        ("vp8enc", "webmmux", "vp8dec", "matroskademux", "webm"),
        ("jpegenc", "matroskamux", "jpegdec", "matroskademux", "mkv"),
        ("jpegenc", "avimux", "jpegdec", "avidemux", "avi"),
    ];
    let mut missing = String::new();
    for (enc, mux, dec, demux, ext) in choices {
        let lacking: Vec<&str> = [enc, mux, dec, demux, "videotestsrc", "videoconvert"]
            .into_iter()
            .filter(|e| gst::ElementFactory::find(e).is_none())
            .collect();
        if !lacking.is_empty() {
            missing = lacking.join(", ");
            continue;
        }
        let path = dir.join(format!("{stem}.{ext}"));
        let pipeline = gst::Pipeline::new();
        let src = gst::ElementFactory::make("videotestsrc")
            .property("num-buffers", (SECONDS * 15) as i32)
            .property_from_str("pattern", "smpte")
            .build()
            .unwrap();
        let caps = gst::ElementFactory::make("capsfilter")
            .property(
                "caps",
                gst::Caps::builder("video/x-raw")
                    .field("width", SIZE.0 as i32)
                    .field("height", SIZE.1 as i32)
                    .field("framerate", gst::Fraction::new(15, 1))
                    .build(),
            )
            .build()
            .unwrap();
        let convert = gst::ElementFactory::make("videoconvert").build().unwrap();
        let encoder = gst::ElementFactory::make(enc).build().unwrap();
        let muxer = gst::ElementFactory::make(mux).build().unwrap();
        let sink = gst::ElementFactory::make("filesink")
            .property("location", path.to_str().unwrap())
            .build()
            .unwrap();
        let chain = [&src, &caps, &convert, &encoder, &muxer, &sink];
        pipeline.add_many(chain).unwrap();
        gst::Element::link_many(chain).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let done = bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(30),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        let _ = pipeline.set_state(gst::State::Null);
        match done {
            Some(m) if m.type_() == gst::MessageType::Eos => return Ok(path),
            _ => return Err(format!("{enc} ! {mux} did not finish")),
        }
    }
    Err(format!("elements missing: {missing}"))
}

/// Makes a Matroska video with two audio tracks (English; Danish, titled `title`) and
/// an English subtitle stream whose cues are `cues` (start, length, text), 3 s long; the
/// element that is missing when it cannot.
fn make_tracks(
    dir: &Path,
    stem: &str,
    title: &str,
    cues: &[(u64, u64, &str)],
) -> Result<PathBuf, String> {
    if !video::init() {
        return Err("GStreamer does not start".into());
    }
    let needed = [
        "videotestsrc",
        "videoconvert",
        "jpegenc",
        "jpegdec",
        "audiotestsrc",
        "audioconvert",
        "vorbisenc",
        "vorbisdec",
        "taginject",
        "appsrc",
        "matroskamux",
        "matroskademux",
    ];
    let lacking: Vec<&str> = needed
        .into_iter()
        .filter(|e| gst::ElementFactory::find(e).is_none())
        .collect();
    if !lacking.is_empty() {
        return Err(format!("elements missing: {}", lacking.join(", ")));
    }
    let path = dir.join(format!("{stem}.mkv"));
    let audio = |tags: &str| {
        format!(
            "audiotestsrc num-buffers=130 samplesperbuffer=1024 ! audio/x-raw,rate=44100,channels=2 \
             ! audioconvert ! vorbisenc ! taginject tags=\"{tags}\" ! mux. "
        )
    };
    let line = format!(
        "matroskamux name=mux ! filesink location=\"{}\" \
         videotestsrc num-buffers={} pattern=smpte ! video/x-raw,width={},height={},framerate=15/1 \
         ! videoconvert ! jpegenc ! mux. {} {} \
         appsrc name=subs format=time \
         ! taginject tags=\"language-code=en\" ! mux.subtitle_%u",
        path.display(),
        SECONDS * 15,
        SIZE.0,
        SIZE.1,
        audio("language-code=en"),
        audio(&format!("language-code=da,title=\\\"{title}\\\"")),
    );
    let pipeline = gst::parse::launch(&line)
        .map_err(|_| "the pipeline does not build".to_owned())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline".to_owned())?;
    let subs = pipeline
        .by_name("subs")
        .and_then(|e| e.downcast::<gstreamer_app::AppSrc>().ok())
        .ok_or("no appsrc")?;
    subs.set_caps(Some(
        &gst::Caps::builder("text/x-raw")
            .field("format", "utf8")
            .build(),
    ));
    pipeline.set_state(gst::State::Playing).unwrap();
    for &(start, length, text) in cues {
        let mut buffer = gst::Buffer::from_slice(text.as_bytes().to_vec());
        {
            let b = buffer.get_mut().unwrap();
            b.set_pts(gst::ClockTime::from_mseconds(start));
            b.set_duration(gst::ClockTime::from_mseconds(length));
        }
        subs.push_buffer(buffer)
            .map_err(|_| "a cue was refused".to_owned())?;
    }
    let _ = subs.end_of_stream();
    let bus = pipeline.bus().unwrap();
    let done = bus.timed_pop_filtered(
        gst::ClockTime::from_seconds(30),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    let _ = pipeline.set_state(gst::State::Null);
    match done {
        Some(m) if m.type_() == gst::MessageType::Eos => Ok(path),
        _ => Err("the tracks' pipeline did not finish".into()),
    }
}

fn skip(why: &str) {
    eprintln!("skipped: {why}");
}

/// Waits (at most 15 s) until `ready` gives something; `pump` runs between tries.
fn wait<T>(mut ready: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if let Some(v) = ready() {
            return Some(v);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn near(a: Duration, b: Duration, slack: Duration) -> bool {
    a.abs_diff(b) <= slack
}

/// The player: the first frame at the video's own size while paused, its length,
/// frames at the asked size while playing, a seek while paused, the end.
#[test]
fn a_generated_video_plays_from_start_to_end() {
    let s = Scratch::new("video-play");
    let path = match make_video(&s.0, "clip") {
        Ok(p) => p,
        Err(why) => return skip(&why),
    };
    let (send, woke) = mpsc::channel();
    let wake: video::Wake = Arc::new(move |w| {
        let _ = send.send(w);
    });
    let mut player = Player::open(&path, Audio::Silent, wake).expect("the player opens");
    let mut notes = Vec::new();
    let first = wait(|| player.take_frame()).expect("a first frame while paused");
    assert_eq!(first.natural, SIZE);
    assert_eq!(first.image.size(), SIZE, "its own size until fitted");
    assert_eq!(first.image.pixels.len(), (SIZE.0 * SIZE.1 * 4) as usize);
    assert!(
        first.image.pixels.chunks(4).all(|p| p[3] == 255),
        "opaque, so premultiplied as it is"
    );
    wait(|| {
        notes.extend(player.notes());
        notes.contains(&Note::Ready).then_some(())
    })
    .expect("ready");
    let length = player.duration().expect("a length");
    assert!(
        near(
            length,
            Duration::from_secs(SECONDS.into()),
            Duration::from_millis(150)
        ),
        "{length:?}"
    );
    assert!(
        woke.try_iter().any(|w| w == Woke::Frame),
        "frames wake the loop"
    );

    // Frames at the size the stage shows them.
    assert!(player.fit((160, 120)));
    assert!(!player.fit((160, 120)), "unchanged");
    player.play();
    let small = wait(|| player.take_frame().filter(|f| f.image.size() == (160, 120)))
        .expect("a frame at the fitted size");
    assert_eq!(small.natural, SIZE, "the proportions stay the video's");
    wait(|| {
        notes.extend(player.notes());
        notes.contains(&Note::Playing).then_some(())
    })
    .expect("playing");

    // Paused, then sought: a new frame is shown at once, nothing more after it.
    player.pause();
    wait(|| {
        notes.extend(player.notes());
        notes.contains(&Note::Paused).then_some(())
    })
    .expect("paused");
    std::thread::sleep(Duration::from_millis(200));
    while player.take_frame().is_some() {}
    player.seek(Duration::from_secs(2), true);
    wait(|| player.take_frame()).expect("the frame sought to");
    let at = wait(|| player.position()).unwrap();
    assert!(
        near(at, Duration::from_secs(2), Duration::from_millis(100)),
        "{at:?}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(player.take_frame().is_none(), "paused: no frames (idle)");

    // On to the end.
    player.play();
    wait(|| {
        notes.extend(player.notes());
        notes.contains(&Note::Ended).then_some(())
    })
    .expect("the end");
    assert!(
        !notes.iter().any(|n| matches!(n, Note::Trouble(_))),
        "{notes:?}"
    );
}

/// A file that is not a video GStreamer knows says so; one that is gone fails; none
/// of it panics or prints.
#[test]
fn a_file_that_is_no_video_says_so() {
    if !video::init() {
        return skip("GStreamer does not start");
    }
    let s = Scratch::new("video-bad");
    let bad = s.0.join("noise.mp4");
    std::fs::write(&bad, vec![0x5Au8; 64 * 1024]).unwrap();
    let wake: video::Wake = Arc::new(|_| {});
    let player = Player::open(&bad, Audio::Silent, wake.clone()).expect("opens");
    let trouble = wait(|| {
        player.notes().into_iter().find_map(|n| match n {
            Note::Trouble(t) => Some(t),
            _ => None,
        })
    })
    .expect("a trouble note");
    assert_eq!(trouble, Trouble::Format);
    assert_eq!(video::probe_length(&bad), None);
    let gone = Player::open(&s.0.join("gone.mp4"), Audio::Silent, wake.clone());
    let failed = match gone {
        Err(t) => Some(t),
        Ok(p) => wait(|| {
            p.notes().into_iter().find_map(|n| match n {
                Note::Trouble(t) => Some(t),
                _ => None,
            })
        }),
    };
    assert!(failed.is_some(), "a file that is gone does not play");
    assert!(
        Player::open(Path::new("relative.mp4"), Audio::Silent, wake).is_err(),
        "only absolute paths"
    );
}

/// Through Gallery's window: opened from a path (as from Files), it plays at once,
/// the controls learn its length, Space pauses, the end is reached, and its folder's
/// other videos are around it; the library's badge shows the length read on a
/// thread.
#[test]
fn a_video_opened_in_gallery_plays() {
    let s = Scratch::new("video-app");
    let videos = s.0.join("Videos");
    std::fs::create_dir_all(&videos).unwrap();
    let path = match make_video(&videos, "clip") {
        Ok(p) => p,
        Err(why) => return skip(&why),
    };
    let other = videos.join("other.mkv");
    std::fs::write(&other, b"not a video").unwrap();
    assert!(video::probe_length(&path).is_some_and(|d| near(
        d,
        Duration::from_secs(SECONDS.into()),
        Duration::from_millis(150)
    )));
    let places = Places {
        home: Some(s.0.clone()),
        roots: library::watched(&s.0),
        store: None,
    };
    let mut app = GalleryApp::new(places)
        .with_icons(icons(&s.0))
        .with_playback(Audio::Silent);
    app.set_size((1280, 800));
    app.open_path(&path);
    assert_eq!(app.screen, Screen::Viewer);
    assert_eq!(app.viewer_at().1, 2, "its folder's videos around it");
    assert!(app.video_controls().playing, "plays when opened");
    wait(|| {
        app.pump_video();
        app.video_controls().duration
    })
    .expect("the length");
    assert!(app.control("Pause").is_some());
    wait(|| {
        app.pump_video();
        (app.video_controls().position > Duration::from_millis(500)).then_some(())
    })
    .expect("the elapsed time moves");
    app.ui.refocus(None);
    let send = |app: &mut GalleryApp, input: Input| {
        if app.input(&input) {
            let _ = View::input(&mut app.ui, input, Duration::ZERO);
        }
        app.react(None);
    };
    send(&mut app, Input::Key(Key::Space));
    assert!(!app.video_controls().playing);
    assert!(app.control("Play").is_some());
    send(&mut app, Input::Key(Key::Space));
    wait(|| {
        app.pump_video();
        app.video_controls().ended.then_some(())
    })
    .expect("the end");
    assert!(app.control("Play").is_some(), "Play starts it again");
    assert_eq!(app.video_controls().trouble, None);
    // The other one is no video: the viewer says so.
    send(&mut app, Input::Key(Key::Escape));
    app.open_path(&other);
    let trouble = wait(|| {
        app.pump_video();
        app.video_controls().trouble
    });
    assert_eq!(trouble, Some(Trouble::Format));
}

/// Tracks for real: a generated video with two audio tracks and a subtitle stream is
/// probed (its length, what it holds, a thumbnail a tenth in, no larger than the
/// library's), and played: the second audio track is chosen while it plays, and the
/// subtitle stream's cues arrive at their times.
#[test]
fn tracks_are_listed_switched_and_subtitled() {
    let s = Scratch::new("video-tracks");
    let cues = [(400, 900, "Hello there"), (1600, 900, "Second <b>line</b>")];
    let path = match make_tracks(&s.0, "tracks", "Director's commentary", &cues) {
        Ok(p) => p,
        Err(why) => return skip(&why),
    };
    let probe = video::probe(&path, true);
    let length = probe.length.expect("a length");
    assert!(
        near(
            length,
            Duration::from_secs(SECONDS.into()),
            Duration::from_millis(200)
        ),
        "{length:?}"
    );
    let info = probe.info.expect("what it holds");
    assert_eq!(info.size, Some(SIZE));
    assert_eq!(info.frame_rate, Some((15, 1)));
    assert_eq!(info.container.as_deref(), Some("Matroska"));
    assert_eq!(info.audio.len(), 2, "{:?}", info.audio);
    assert_eq!(info.audio[0].language.as_deref(), Some("English"));
    assert_eq!(info.audio[0].chip(1), "EN");
    assert_eq!(info.audio[1].language.as_deref(), Some("Danish"));
    assert_eq!(
        info.audio[1].title.as_deref(),
        Some("Director's commentary")
    );
    assert_eq!(info.audio[1].name(2), "Director's commentary (Danish)");
    assert_eq!(info.audio[0].channels, Some(2));
    assert_eq!(info.audio[0].rate, Some(44_100));
    assert_eq!(info.text.len(), 1, "{:?}", info.text);
    assert_eq!(info.text[0].language.as_deref(), Some("English"));
    let thumb = probe.thumb.expect("a thumbnail");
    let side = thumb.width.max(thumb.height);
    assert!(
        (64..=sash_gallery::thumbs::THUMB_SIDE).contains(&side),
        "{side}"
    );
    assert_eq!(
        thumb.width * SIZE.1 / thumb.height,
        SIZE.0,
        "its proportions"
    );

    let wake: video::Wake = Arc::new(|_| {});
    let player = Player::open(&path, Audio::Silent, wake).expect("opens");
    wait(|| player.notes().contains(&Note::Ready).then_some(())).expect("ready");
    assert_eq!(player.info().audio.len(), 2);
    assert_eq!(player.audio_track(), 0);
    player.set_text_track(Some(0));
    player.play();
    let mut notes = Vec::new();
    wait(|| {
        notes.extend(player.notes());
        notes.contains(&Note::Playing).then_some(())
    })
    .expect("playing");
    player.set_audio_track(1);
    assert!(
        wait(|| (player.audio_track() == 1).then_some(())).is_some(),
        "switched while it plays"
    );
    player.set_audio_track(7);
    assert_eq!(player.audio_track(), 1, "no such track: nothing changes");
    wait(|| {
        notes.extend(player.notes());
        notes.contains(&Note::Ended).then_some(())
    })
    .expect("the end");
    let got = player.cues();
    let texts: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["Hello there", "Second line"], "markup out");
    assert!(near(
        got[0].start,
        Duration::from_millis(400),
        Duration::from_millis(50)
    ));
    assert!(near(
        got[0].end,
        Duration::from_millis(1300),
        Duration::from_millis(50)
    ));
    // Turned off: what was kept goes.
    player.set_text_track(None);
    assert!(player.cues().is_empty());
    drop(player);
    // Turned on while it plays (after a seek back to where it is, as the window does).
    let wake: video::Wake = Arc::new(|_| {});
    let player = Player::open(&path, Audio::Silent, wake).expect("opens");
    wait(|| player.notes().contains(&Note::Ready).then_some(())).expect("ready");
    player.set_text_track(None);
    player.play();
    std::thread::sleep(Duration::from_millis(500));
    player.set_text_track(Some(0));
    let at = player.position().unwrap_or_default();
    player.seek(at, true);
    wait(|| player.notes().contains(&Note::Ended).then_some(())).expect("the end");
    let texts: Vec<String> = player.cues().into_iter().map(|c| c.text).collect();
    assert!(texts.contains(&"Second line".to_owned()), "{texts:?}");
}

/// Through the window: the pickers show for the generated video's tracks, a choice
/// reaches the player, and a subtitle shows while it plays.
#[test]
fn the_pickers_drive_the_player() {
    let s = Scratch::new("video-pickers");
    let videos = s.0.join("Videos");
    std::fs::create_dir_all(&videos).unwrap();
    let cues = [(0, 2900, "All the way")];
    let path = match make_tracks(&videos, "tracks", "Commentary", &cues) {
        Ok(p) => p,
        Err(why) => return skip(&why),
    };
    let places = Places {
        home: Some(s.0.clone()),
        roots: library::watched(&s.0),
        store: None,
    };
    let mut app = GalleryApp::new(places)
        .with_icons(icons(&s.0))
        .with_playback(Audio::Silent);
    app.set_size((1280, 800));
    app.open_path(&path);
    wait(|| {
        app.pump_video();
        app.control("Audio track 1 of 2")
    })
    .expect("the audio picker");
    let cc = app
        .control("Subtitles: off")
        .expect("the subtitles' picker");
    let send = |app: &mut GalleryApp, input: Input| {
        if app.input(&input) {
            let _ = View::input(&mut app.ui, input, Duration::ZERO);
        }
        app.react(None);
    };
    // Subtitles on by the keyboard: the picker, Down to the stream, Enter.
    app.ui.refocus(Some(cc));
    send(&mut app, Input::Key(Key::Enter));
    send(&mut app, Input::Key(Key::Down));
    send(&mut app, Input::Key(Key::Enter));
    assert_eq!(app.subtitles_shown().0, sash_gallery::app::Subs::Stream(0));
    wait(|| {
        app.pump_video();
        app.subtitles_shown().1.filter(|t| t == "All the way")
    })
    .expect("the cue shows while it plays");
    // The commentary.
    let audio = app.control("Audio track 1 of 2").unwrap();
    app.ui.refocus(Some(audio));
    send(&mut app, Input::Key(Key::Enter));
    send(&mut app, Input::Key(Key::Down));
    send(&mut app, Input::Key(Key::Enter));
    assert!(app.control("Audio track 2 of 2").is_some());
}

/// The leak test: a child process plays a video whose name holds a marker (and opens a
/// broken one and reads a length), with GStreamer's debug log asked for in its
/// environment; the marker is in none of its output. A second child starts GStreamer
/// without Gallery's quiet start and shows the marker does reach the output that way,
/// so the check can see a leak.
#[test]
fn file_names_never_reach_the_output() {
    const MARKER: &str = "zqxMARKERvideo";
    if let Ok(mode) = std::env::var("SASH_GALLERY_LEAK_CHILD") {
        let (how, dir) = mode.split_once(':').unwrap();
        let dir = PathBuf::from(dir);
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| {
                let p = p.to_string_lossy();
                p.contains(MARKER) && !p.contains("broken") && !p.contains("tracks")
            })
            .unwrap();
        if how == "loud" {
            // GStreamer as it starts by itself: its log goes to stderr.
            gst::init().unwrap();
            let playbin = gst::ElementFactory::make("playbin")
                .property("uri", format!("file://{}", path.display()))
                .property(
                    "video-sink",
                    gst::ElementFactory::make("fakesink").build().unwrap(),
                )
                .build()
                .unwrap();
            let _ = playbin.set_state(gst::State::Paused);
            let _ = playbin.state(gst::ClockTime::from_seconds(5));
            let _ = playbin.set_state(gst::State::Null);
            return;
        }
        let wake: video::Wake = Arc::new(|_| {});
        let player = Player::open(&path, Audio::Silent, wake.clone()).unwrap();
        player.play();
        let _ = wait(|| player.notes().contains(&Note::Ended).then_some(()));
        drop(player);
        let broken = dir.join(format!("{MARKER}-broken.mp4"));
        let p = Player::open(&broken, Audio::Silent, wake).unwrap();
        let _ = wait(|| {
            p.notes()
                .iter()
                .any(|n| matches!(n, Note::Trouble(_)))
                .then_some(())
        });
        let _ = video::probe_length(&path);
        let _ = video::probe_length(&broken);
        // Track titles and cue text hold the marker too: probed, played with the
        // subtitles on, and shown in the window's details pane.
        if let Some(tracks) = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.to_string_lossy().contains("tracks"))
        {
            let probe = video::probe(&tracks, true);
            assert!(probe.info.is_some_and(|i| i.audio.len() == 2));
            let wake: video::Wake = Arc::new(|_| {});
            let player = Player::open(&tracks, Audio::Silent, wake).unwrap();
            let _ = wait(|| player.notes().contains(&Note::Ready).then_some(()));
            player.set_text_track(Some(0));
            player.play();
            let _ = wait(|| player.notes().contains(&Note::Ended).then_some(()));
            assert!(!player.cues().is_empty(), "the cues arrived");
        }
        let mut app = GalleryApp::new(Places::default()).with_playback(Audio::Silent);
        app.open_path(&broken);
        let _ = wait(|| {
            app.pump_video();
            app.video_controls().trouble
        });
        return;
    }
    let s = Scratch::new("video-leak");
    if let Err(why) = make_video(&s.0, &format!("clip-{MARKER}")) {
        return skip(&why);
    }
    std::fs::write(s.0.join(format!("{MARKER}-broken.mp4")), vec![7u8; 4096]).unwrap();
    let cue = format!("Cue {MARKER}");
    let tracks = make_tracks(
        &s.0,
        &format!("tracks-{MARKER}"),
        &format!("Title {MARKER}"),
        &[(100, 2000, cue.as_str())],
    );
    if let Err(why) = &tracks {
        skip(&format!("the tracks' part: {why}"));
    }
    let run = |how: &str| {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "file_names_never_reach_the_output",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(
                "SASH_GALLERY_LEAK_CHILD",
                format!("{how}:{}", s.0.display()),
            )
            .env(
                "GST_DEBUG",
                "filesrc:6,playbin:6,uridecodebin:6,GST_STATES:4",
            )
            .env("GST_DEBUG_NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "the {how} child failed");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        text
    };
    let quiet = run("quiet");
    assert!(quiet.contains("1 passed"), "the child ran: {quiet}");
    assert!(!quiet.contains(MARKER), "a file name reached the output");
    let loud = run("loud");
    assert!(
        loud.contains(MARKER),
        "GStreamer's own log shows the name (the check can see a leak)"
    );
}

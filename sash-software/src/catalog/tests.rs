// SPDX-License-Identifier: Apache-2.0

//! Catalogue tests: made-up collections only.

use std::{io::Write, path::PathBuf};

use sash_text::ClientText;

use super::*;

/// A scratch directory for this test (removed when dropped).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sash-software-catalog-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(bytes).unwrap();
    enc.finish().unwrap()
}

fn text(s: &str) -> ClientText {
    ClientText::from(s)
}

const MADE_UP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>org.example.Zebra.desktop</id>
    <name>zebra Paint</name>
    <name xml:lang="da">Zebra Maling</name>
    <summary xml:lang="de">Malen mit Streifen</summary>
    <summary>Paint with stripes</summary>
    <developer><name>Made-up Studio</name></developer>
    <project_license>GPL-3.0-or-later AND (MIT OR Apache-2.0)</project_license>
    <description>
      <p>First <em>bold</em>   claim
         over lines.</p>
      <ul><li>One</li><li><code>two</code> items</li></ul>
      <p xml:lang="de">Nicht englisch</p>
      <ol><li>Three</li></ol>
    </description>
    <description xml:lang="fr"><p>Pas anglais</p></description>
    <categories><category>Graphics</category><category>Utility</category><category>GTK</category></categories>
    <keywords><keyword>drawing</keyword><keyword xml:lang="de">zeichnen</keyword></keywords>
    <icon type="cached" height="64" width="64">org.example.Zebra.png</icon>
    <icon type="cached" height="128" width="128">org.example.Zebra.png</icon>
    <releases>
      <release timestamp="1700000000" version="1.0"/>
      <release timestamp="1750000000" version="2.0"/>
    </releases>
    <custom><value key="flathub::verification::verified">true</value></custom>
    <bundle type="flatpak" runtime="org.example.Platform/x86_64/1">app/org.example.Zebra/x86_64/stable</bundle>
  </component>
  <component type="desktop">
    <id>org.example.Aardvark</id>
    <name>Aardvark</name>
    <name xml:lang="en-shaw">not this one</name>
    <summary>A burrowing editor for zebra files</summary>
    <developer_name>Old Style Dev</developer_name>
    <project_license>LicenseRef-proprietary=https://example.invalid/eula</project_license>
    <categories><category>Development</category><category>Game</category></categories>
    <releases><release date="2024-02-29" version="1"/></releases>
    <icon type="cached" height="64" width="64">org.example.Aardvark.png</icon>
    <bundle type="flatpak">app/org.example.Aardvark/x86_64/lts</bundle>
  </component>
  <component type="runtime">
    <id>org.example.Platform</id>
    <name>A runtime</name>
    <summary>Skipped</summary>
    <bundle type="flatpak">runtime/org.example.Platform/x86_64/1</bundle>
  </component>
  <component type="addon"><id>org.example.Zebra.Plugin</id><name>Addon</name></component>
  <component type="font"><id>org.example.Font</id><name>Font</name></component>
  <component type="codec"><id>org.example.Codec</id><name>Codec</name></component>
  <component type="desktop-application">
    <id>org.example.NoBundle</id>
    <name>Mule</name>
    <categories><category>Network</category><category>AudioVideo</category></categories>
  </component>
  <component type="desktop-application">
    <id>org.example.NoName</id>
    <summary>No name: skipped</summary>
  </component>
  <component type="desktop-application">
    <id>org.example.BadRef</id><name>Bad ref</name>
    <bundle type="flatpak">app/-rf.example.x/x86_64/stable</bundle>
  </component>
  <component type="desktop-application">
    <id>../etc/passwd</id><name>Traversal id</name>
  </component>
  <component type="desktop-application">
    <id>two.dots</id><name>Too few parts</name>
  </component>
  <component type="desktop-application">
    <id>org.example.Zebra</id><name>Duplicate id</name>
  </component>
  <component type="desktop-application">
    <id>org.example.Icons</id><name>Icons</name>
    <icon type="cached" height="128" width="128">../../../secret.png</icon>
    <icon type="cached" height="64" width="64">/etc/passwd</icon>
    <icon type="cached" height="64" width="64">missing.png</icon>
    <icon type="stock">org.example.Icons</icon>
  </component>
</components>
"#;

fn made_up_dir() -> (Scratch, PathBuf) {
    let dir = Scratch::new("made-up");
    let active = dir.0.join("active");
    for size in ["64x64", "128x128"] {
        std::fs::create_dir_all(active.join("icons").join(size)).unwrap();
    }
    std::fs::write(active.join("icons/128x128/org.example.Zebra.png"), b"png").unwrap();
    std::fs::write(active.join("icons/64x64/org.example.Zebra.png"), b"png").unwrap();
    std::fs::write(active.join("icons/64x64/org.example.Aardvark.png"), b"png").unwrap();
    std::fs::write(dir.0.join("secret.png"), b"png").unwrap();
    let path = active.join("appstream.xml.gz");
    std::fs::write(&path, gzip(MADE_UP.as_bytes())).unwrap();
    (dir, path)
}

#[test]
fn made_up_collection_is_listed() {
    let (_dir, path) = made_up_dir();
    let catalog = Catalog::load(&path).unwrap();
    let ids: Vec<&str> = catalog.apps().iter().map(|a| a.id.as_str()).collect();
    // Sorted by name, caseless: Aardvark, Icons, Mule, zebra Paint.
    assert_eq!(
        ids,
        [
            "org.example.Aardvark",
            "org.example.Icons",
            "org.example.NoBundle",
            "org.example.Zebra"
        ]
    );

    let zebra = catalog.get("org.example.Zebra").unwrap();
    assert!(zebra.name == text("zebra Paint"));
    assert!(zebra.summary == text("Paint with stripes"));
    assert!(zebra.developer == Some(text("Made-up Studio")));
    assert!(zebra.free);
    assert!(zebra.license == Some(text("GPL-3.0-or-later AND (MIT OR Apache-2.0)")));
    assert!(zebra.verified);
    assert_eq!(zebra.branch, "stable");
    assert_eq!(zebra.updated, Some(1_750_000_000));
    assert_eq!(zebra.categories, [Category::Create, Category::Utilities]);
    let want = ["First bold claim over lines.", "One", "two items", "Three"];
    assert_eq!(zebra.description.len(), want.len());
    for (got, want) in zebra.description.iter().zip(want) {
        assert!(*got == text(want));
    }
    assert_eq!(
        zebra.icon.as_deref(),
        Some(
            path.parent()
                .unwrap()
                .join("icons/128x128/org.example.Zebra.png")
        )
        .as_deref()
    );

    let aardvark = catalog.get("org.example.Aardvark").unwrap();
    assert!(aardvark.name == text("Aardvark"));
    assert!(aardvark.developer == Some(text("Old Style Dev")));
    assert!(!aardvark.free);
    assert!(!aardvark.verified);
    assert_eq!(aardvark.branch, "lts");
    // 2024-02-29T00:00:00Z.
    assert_eq!(aardvark.updated, Some(1_709_164_800));
    assert_eq!(aardvark.categories, [Category::Games, Category::Develop]);
    assert!(
        aardvark
            .icon
            .as_deref()
            .unwrap()
            .ends_with("64x64/org.example.Aardvark.png")
    );

    // Missing fields are empty, not a failure.
    let mule = catalog.get("org.example.NoBundle").unwrap();
    assert!(mule.summary.is_empty());
    assert!(mule.description.is_empty());
    assert!(mule.developer.is_none() && mule.license.is_none() && !mule.free);
    assert!(mule.icon.is_none() && mule.updated.is_none());
    assert_eq!(mule.categories, [Category::Internet, Category::AudioVideo]);

    // Traversal and absolute icon names, and a missing file, give no icon.
    assert!(catalog.get("org.example.Icons").unwrap().icon.is_none());
    // Skipped: runtime, addon, font, codec, no name, a bad ref, bad ids.
    for id in [
        "org.example.Platform",
        "org.example.Zebra.Plugin",
        "org.example.NoName",
        "org.example.BadRef",
        "two.dots",
    ] {
        assert!(catalog.get(id).is_none(), "{id} should be skipped");
    }
}

#[test]
fn search_categories_and_recent() {
    let (_dir, path) = made_up_dir();
    let catalog = Catalog::load(&path).unwrap();
    let ids = |v: Vec<usize>| -> Vec<String> {
        v.into_iter()
            .map(|i| catalog.apps()[i].id.clone())
            .collect()
    };
    // "zebra": the name prefix first, then the summary match.
    assert_eq!(
        ids(catalog.search("  ZEBRA ")),
        ["org.example.Zebra", "org.example.Aardvark"]
    );
    // A word of the name before a keyword match.
    assert_eq!(ids(catalog.search("paint")), ["org.example.Zebra"]);
    assert_eq!(ids(catalog.search("drawing")), ["org.example.Zebra"]);
    // German keywords are not English.
    assert!(catalog.search("zeichnen").is_empty());
    assert!(catalog.search("").is_empty());
    assert_eq!(ids(catalog.search("nobundle")), ["org.example.NoBundle"]);

    assert_eq!(
        ids(catalog.in_category(Category::Games)),
        ["org.example.Aardvark"]
    );
    assert!(catalog.in_category(Category::Work).is_empty());
    assert_eq!(
        ids(catalog.recently_updated(5)),
        ["org.example.Zebra", "org.example.Aardvark"]
    );
    assert_eq!(ids(catalog.recently_updated(1)), ["org.example.Zebra"]);
}

#[test]
fn categories_have_titles() {
    let titles: Vec<&str> = Category::ALL.iter().map(|c| c.title()).collect();
    assert_eq!(
        titles,
        [
            "Create",
            "Work",
            "Play",
            "Develop",
            "Internet",
            "Listen and watch",
            "Utilities"
        ]
    );
    assert_eq!(
        Category::from_freedesktop("Photography"),
        Some(Category::Create)
    );
    assert_eq!(Category::from_freedesktop("Science"), Some(Category::Work));
    assert_eq!(
        Category::from_freedesktop("WebBrowser"),
        Some(Category::Internet)
    );
    assert_eq!(
        Category::from_freedesktop("Video"),
        Some(Category::AudioVideo)
    );
    assert_eq!(
        Category::from_freedesktop("Accessibility"),
        Some(Category::Utilities)
    );
    assert_eq!(Category::from_freedesktop("GTK"), None);
}

#[test]
fn ids_and_branches() {
    for good in ["org.example.App", "io.github.some_one.Tool-2", "a.b.c"] {
        assert!(valid_app_id(good), "{good}");
    }
    let long = format!("org.example.{}", "x".repeat(250));
    for bad in [
        "",
        "ab",
        "org.example",
        "-org.example.App",
        ".org.example.App",
        "org..example.App",
        "org.example.App.",
        "org.example/App.x",
        "org.example.App x",
        "1org.example.App",
        "org.example.Äpp",
        long.as_str(),
    ] {
        assert!(!valid_app_id(bad), "{bad:?}");
    }
    assert!(valid_branch("stable") && valid_branch("21.08"));
    assert!(!valid_branch("") && !valid_branch("-x") && !valid_branch("a/b"));
}

#[test]
fn licences() {
    for free in [
        "GPL-3.0+",
        "MIT",
        "GPL-2.0+ and GFDL-1.3",
        "Apache-2.0 WITH LLVM-exception",
        "BSD-3-Clause AND (Artistic-2.0 OR GPL-2.0-or-later)",
        "MIT OR CC0-1.0",
    ] {
        assert!(is_free_license(free), "{free}");
    }
    for not_free in [
        "",
        "LicenseRef-proprietary",
        "LicenseRef-proprietary=https://example.invalid/eula",
        "MIT OR LicenseRef-proprietary",
        "CC-BY-NC-SA-4.0",
        "Made-up-1.0",
        "AND",
    ] {
        assert!(!is_free_license(not_free), "{not_free}");
    }
}

#[test]
fn long_paragraphs_end_in_an_ellipsis_and_paragraphs_are_capped() {
    let long = "word ".repeat(400);
    let many: String = (0..20).map(|i| format!("<p>paragraph {i}</p>")).collect();
    let xml = format!(
        r#"<components><component type="desktop-application"><id>org.example.Long</id>
        <name>Long</name><description><p>{long}</p></description></component>
        <component type="desktop-application"><id>org.example.Many</id><name>Many</name>
        <description>{many}</description></component></components>"#
    );
    let catalog = Catalog::parse(xml.as_bytes(), None).unwrap();
    let para = &catalog.get("org.example.Long").unwrap().description[0];
    assert!(para.len() <= MAX_PARAGRAPH_BYTES && !para.was_cut());
    let mut want = "word ".repeat(198);
    want.push_str("word…");
    assert!(*para == text(&want));
    let many = &catalog.get("org.example.Many").unwrap().description;
    assert_eq!(many.len(), MAX_PARAGRAPHS);
    assert!(many[7] == text("paragraph 7"));
}

#[test]
fn hostile_input_is_refused() {
    // A billion-laughs DTD.
    let laughs = r#"<?xml version="1.0"?>
<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
<!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">]>
<components><component type="desktop-application"><id>org.example.L</id><name>&lol3;</name></component></components>"#;
    assert_eq!(
        Catalog::parse(laughs.as_bytes(), None).err(),
        Some(CatalogError::BadXml)
    );
    // An external entity.
    let external =
        r#"<!DOCTYPE c [<!ENTITY x SYSTEM "file:///etc/passwd">]><components>&x;</components>"#;
    assert_eq!(
        Catalog::parse(external.as_bytes(), None).err(),
        Some(CatalogError::BadXml)
    );
    // Deep nesting inside a description: parsed without recursion, or refused.
    let depth = 200_000;
    let deep = format!(
        r#"<components><component type="desktop-application"><id>org.example.Deep</id>
        <name>Deep</name><description><p>{}x{}</p></description></component></components>"#,
        "<em>".repeat(depth),
        "</em>".repeat(depth)
    );
    // roxmltree parses it (it does not recurse per element); gathering the text is
    // iterative too.
    let c = Catalog::parse(deep.as_bytes(), None).unwrap();
    assert!(c.get("org.example.Deep").unwrap().description[0] == text("x"));
    // Over the node cap.
    let many_nodes = format!(
        "<components>{}</components>",
        "<x/>".repeat(MAX_NODES as usize)
    );
    assert_eq!(
        Catalog::parse(many_nodes.as_bytes(), None).err(),
        Some(CatalogError::BadXml)
    );
    // Not XML, not UTF-8, not a collection.
    assert_eq!(
        Catalog::parse(b"<components>", None).err(),
        Some(CatalogError::BadXml)
    );
    assert_eq!(
        Catalog::parse(b"<components>\xff</components>", None).err(),
        Some(CatalogError::BadXml)
    );
    assert_eq!(
        Catalog::parse(b"<html/>", None).err(),
        Some(CatalogError::NotCatalog)
    );
}

#[test]
fn file_caps() {
    let dir = Scratch::new("caps");
    // Missing.
    assert_eq!(
        Catalog::load(&dir.0.join("nothing.xml.gz")).err(),
        Some(CatalogError::Missing)
    );
    // Not gzip.
    let plain = dir.0.join("plain.xml.gz");
    std::fs::write(&plain, b"<components/>").unwrap();
    assert_eq!(Catalog::load(&plain).err(), Some(CatalogError::NotGzip));
    // A gzip bomb: well over MAX_XML once inflated, tiny on disk (one member of
    // 1 MiB of spaces, repeated; every member is read).
    let bomb = dir.0.join("bomb.xml.gz");
    let member = gzip(&vec![b' '; 1 << 20]);
    let members = (MAX_XML >> 20) as usize + 2;
    std::fs::write(&bomb, member.repeat(members)).unwrap();
    assert!(std::fs::metadata(&bomb).unwrap().len() < MAX_COMPRESSED);
    assert_eq!(Catalog::load(&bomb).err(), Some(CatalogError::TooLarge));
    // Over MAX_COMPRESSED on disk (a sparse file: nothing is written).
    let huge = dir.0.join("huge.xml.gz");
    let file = std::fs::File::create(&huge).unwrap();
    file.set_len(MAX_COMPRESSED + 1).unwrap();
    assert_eq!(Catalog::load(&huge).err(), Some(CatalogError::TooLarge));
    // A corrupt gzip stream.
    let corrupt = dir.0.join("corrupt.xml.gz");
    let mut bytes = gzip(MADE_UP.as_bytes());
    let mid = bytes.len() / 2;
    bytes.truncate(mid);
    std::fs::write(&corrupt, bytes).unwrap();
    assert_eq!(Catalog::load(&corrupt).err(), Some(CatalogError::NotGzip));
}

#[test]
fn paths() {
    let home = std::path::Path::new("/home/made-up");
    let want = format!(
        "/home/made-up/.local/share/flatpak/appstream/flathub/{}/active/appstream.xml.gz",
        flatpak_arch()
    );
    assert_eq!(user_catalog(home), std::path::Path::new(&want));
}

#[test]
fn dates() {
    assert_eq!(parse_date("1970-01-01"), Some(0));
    assert_eq!(parse_date("2026-12-14T10:00:00Z"), Some(1_797_206_400));
    assert_eq!(parse_date("2026-13-01"), None);
    assert_eq!(parse_date("soon"), None);
}

#[test]
fn an_id_on_two_branches_keeps_stable() {
    let xml = r#"<components>
      <component type="desktop"><id>org.example.Two</id><name>Two LTS</name>
        <bundle type="flatpak">app/org.example.Two/x86_64/lts</bundle></component>
      <component type="desktop-application"><id>org.example.Two</id><name>Two</name>
        <bundle type="flatpak">app/org.example.Two/x86_64/stable</bundle></component>
      <component type="desktop-application"><id>org.example.Two</id><name>Two again</name>
        <bundle type="flatpak">app/org.example.Two/x86_64/beta</bundle></component>
      <component type="desktop-application"><id>org.example.Plugin</id><name>Plugin</name>
        <bundle type="flatpak">runtime/org.example.Plugin/x86_64/25.08</bundle></component>
    </components>"#;
    let catalog = Catalog::parse(xml.as_bytes(), None).unwrap();
    assert_eq!(catalog.len(), 1);
    let two = catalog.get("org.example.Two").unwrap();
    assert_eq!(two.branch, "stable");
    assert!(two.name == text("Two"));
}

const STORE: &str = r##"<components version="0.8" origin="flathub">
  <component type="desktop-application">
    <id>org.example.Brush</id><name>Brush</name><summary>Paint</summary>
    <developer><name>Brush Makers</name></developer>
    <description xml:lang="en"><p>Paint things.</p></description>
    <categories><category>Graphics</category><category>RasterGraphics</category>
      <category>MadeUpCategory</category></categories>
    <keywords><keyword>photoshop</keyword><keyword>painting</keyword></keywords>
    <branding><color type="primary" scheme_preference="light">#A0C4FF</color>
      <color type="primary" scheme_preference="dark">#7A3B52</color>
      <color type="primary" scheme_preference="dark">red</color></branding>
    <screenshots><screenshot><caption>  Many   layers </caption>
        <image type="thumbnail" width="752" height="423">https://dl.flathub.org/a.png</image></screenshot>
      <screenshot type="default">
        <image type="thumbnail" width="752" height="423">https://dl.flathub.org/b.png</image></screenshot></screenshots>
    <releases><release timestamp="1750000000" version="2.0"><description><p>Faster.</p><p>Better.</p></description></release>
      <release timestamp="1700000000" version="1.0"><description><p>First.</p></description></release></releases>
    <custom><value key="flathub::verification::verified">true</value>
      <value key="flathub::verification::website">brush.example</value></custom>
  </component>
  <component type="desktop-application">
    <id>org.example.Pencil</id><name>Pencil</name><summary>Draw</summary>
    <developer><name>Brush Makers</name></developer>
    <categories><category>RasterGraphics</category></categories>
    <branding><color type="primary">#112233</color></branding>
    <custom><value key="flathub::verification::website">pencil.example</value></custom>
  </component>
  <component type="desktop-application">
    <id>org.example.Canvas</id><name>Canvas</name><summary>Draw too</summary>
    <categories><category>RasterGraphics</category></categories>
    <keywords><keyword>photoshop</keyword></keywords>
    <releases><release timestamp="1750000000" version="1"/></releases>
    <custom><value key="flathub::verification::verified">true</value>
      <value key="flathub::verification::website">bad host/..</value></custom>
  </component>
</components>"##;

#[test]
fn what_the_store_pages_need() {
    let c = Catalog::parse(STORE.as_bytes(), None).unwrap();
    let brush = c.get("org.example.Brush").unwrap();
    assert_eq!(
        brush.brand.map(|b| b.map(|b| b.hex_string())),
        [Some("#A0C4FF".into()), Some("#7A3B52".into())]
    );
    assert!(brush.version == Some(text("2.0")));
    assert!(brush.notes == [text("Faster."), text("Better.")]);
    assert_eq!(
        (brush.first, brush.updated),
        (Some(1_700_000_000), Some(1_750_000_000))
    );
    assert!(!brush.is_new(1_750_000_100));
    assert_eq!(brush.tags, ["RasterGraphics"]);
    assert_eq!(brush.website.as_deref(), Some("brush.example"));
    // The default screenshot first, its caption with it.
    assert_eq!(brush.screenshots[1], "https://dl.flathub.org/a.png");
    assert!(brush.captions == [None, Some(text("Many layers"))]);
    // A maker nobody checked has no website shown; a strange host neither.
    let pencil = c.get("org.example.Pencil").unwrap();
    assert!(pencil.website.is_none() && pencil.brand[0] == pencil.brand[1]);
    let canvas = c.get("org.example.Canvas").unwrap();
    assert!(canvas.website.is_none() && canvas.verified);
    assert!(canvas.is_new(1_750_000_100) && !canvas.is_new(1_750_000_000 + NEW_FOR));

    let ids = |v: Vec<usize>| {
        v.iter()
            .map(|i| c.apps()[*i].id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(c.by_maker(brush.developer.as_ref().unwrap())),
        ["org.example.Brush", "org.example.Pencil"]
    );
    assert_eq!(ids(c.similar(brush)), ["org.example.Canvas"]);
}

#[test]
fn words_and_slips() {
    let c = Catalog::parse(STORE.as_bytes(), None).unwrap();
    assert_eq!(c.words("p", 3), Vec::<String>::new());
    assert_eq!(c.words("Pa", 3), ["painting"]);
    assert_eq!(c.words("photo", 3), ["photoshop"]);
    assert_eq!(
        c.did_you_mean("phtoshop"),
        Some(("photoshop".into(), false))
    );
    assert_eq!(c.did_you_mean("pecnil"), Some(("pencil".into(), true)));
    assert_eq!(c.did_you_mean("xylophone"), None);
    assert_eq!(c.did_you_mean("pe"), None);
    let chars = |s: &str| s.chars().collect::<Vec<_>>();
    for (a, b, d) in [
        ("", "ab", 2),
        ("ab", "ba", 1),
        ("abc", "abc", 0),
        ("kitten", "sitting", 3),
    ] {
        assert_eq!(slips(&chars(a), &chars(b)), d, "{a} {b}");
    }
}

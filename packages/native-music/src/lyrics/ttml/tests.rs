use super::*;

const START: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:m="http://www.w3.org/ns/ttml#metadata" xml:lang="en"><body><div>"#;
fn song(lines: &str) -> String {
    format!("{START}{lines}</div></body></tt>")
}

#[test]
fn fractional_timing_and_credited_multilingual_lines() {
    let document = song(
        r##"
        <p begin="00:00:01.125" end="00:00:03.250" m:agent="#lead"><span begin="0s" end="600ms">Night</span> <span begin="00:00:02" end="00:00:03">train</span></p>
        <p begin="00:00:01.125" end="00:00:03.250" xml:lang="ja" m:role="translation">夜の列車</p>
    "##,
    );
    let result = parse_ttml(&document, Some(4000)).unwrap();
    assert_eq!(result.display.format, LyricsFormat::Lrc);
    assert_eq!(result.display.lines[0].timestamp_ms, Some(1125));
    assert_eq!(result.display.lines[0].text, "Night train");
    assert_eq!(result.lines[0].agent.as_deref(), Some("#lead"));
    assert_eq!(result.lines[1].language.as_deref(), Some("ja"));
    assert_eq!(result.lines[1].kind, TextKind::Translation);
    let timeline = result.timeline.unwrap();
    assert_eq!(timeline.spans[0].end_ms, 1725);
    assert_eq!(timeline.spans[1].start_ms, 2000);
}

#[test]
fn missing_or_bad_word_keeps_valid_line_and_mixed_plain_downgrades() {
    let valid = song(r#"<p begin="1s" end="5s"><span begin="0s" end="1s">Wind</span> outside</p>"#);
    let result = parse_ttml(&valid, Some(6500)).unwrap();
    assert_eq!(result.display.format, LyricsFormat::Lrc);
    assert_eq!(result.display.lines[0].text, "Wind outside");
    assert!(result.timeline.is_none());
    let invalid = song(
        r#"<p begin="1s" end="3s"><span begin="00:01.500" dur="-2s">fixture</span></p><p>Plain<br/>words</p>"#,
    );
    let result = parse_ttml(&invalid, None).unwrap();
    assert_eq!(result.display.format, LyricsFormat::Plain);
    assert_eq!(result.display.lines[1].text, "Plain words");
    assert!(result.timeline.is_none());
}

#[test]
fn no_dtd_unknown_namespace_or_malformed_xml() {
    for xml in [
        format!(
            r#"<!DOCTYPE tt [<!ENTITY ext SYSTEM "https://example.invalid/token">]>{}"#,
            song("<p>&ext;</p>")
        ),
        song("<p>&unknown;</p>"),
        song("<p>bad</span>"),
        "<tt xmlns=\"https://example.invalid/ttml\"><body><p>Not TTML</p></body></tt>".into(),
        format!(
            "{START}{}<p>Recursive nesting</p>{}</div></body></tt>",
            "<div>".repeat(25),
            "</div>".repeat(25)
        ),
    ] {
        assert!(parse_ttml(&xml, None).is_err());
    }
    assert_eq!(
        parse_ttml(&song("<p> &amp; &#x266b; </p>"), None)
            .unwrap()
            .display
            .lines[0]
            .text,
        "& ♫"
    );
}

#[test]
fn prefixed_elements_and_irrevocable_timing_limits() {
    let xml = r#"<v:tt xmlns:v="http://www.w3.org/ns/ttml"><v:body><v:div><v:p begin="1s" end="3s"><v:span begin="0.5s" end="8s">outside</v:span></v:p></v:div></v:body></v:tt>"#;
    let valid = parse_ttml(xml, Some(3000)).unwrap();
    assert_eq!(valid.display.lines[0].timestamp_ms, Some(1000));
    assert!(valid.timeline.is_none());
}

#[test]
fn inline_translation_never_enters_original_line_or_word_timeline() {
    let xml = song(
        r#"<p begin="1s" end="3s"><span begin="0s" end="1s">Night</span><span m:role="translation" xml:lang="ja">夜</span></p>"#,
    );
    let parsed = parse_ttml(&xml, Some(4000)).unwrap();
    assert_eq!(parsed.display.lines[0].text, "Night");
    assert_eq!(parsed.timeline.unwrap().spans[0].text, "Night");
    assert!(parsed
        .lines
        .iter()
        .any(|line| line.text == "夜" && line.kind == TextKind::Translation));
}

#[test]
fn repeated_chorus_has_two_positions_and_no_invented_word_coverage() {
    let document = song(
        r#"<p begin="1s" end="3s"><span begin="0s" end="1s">光</span></p>
           <p begin="5s" end="7s"><span begin="0s" end="1s">光</span></p>
           <p begin="5s" end="7s" m:role="romanization">hikari</p>
           <p begin="5s" end="7s" m:role="translation">light</p>"#,
    );
    let parsed = parse_ttml(&document, Some(8000)).unwrap();
    assert_eq!(parsed.display.lines.len(), 2);
    assert_eq!(parsed.display.lines[0].text, "光");
    assert_eq!(parsed.display.lines[1].text, "光");
    assert_eq!(parsed.display.lines[0].timestamp_ms, Some(1000));
    assert_eq!(parsed.display.lines[1].timestamp_ms, Some(5000));
    let timeline = parsed.timeline.unwrap();
    assert_eq!(timeline.spans.len(), 2);
    assert_eq!(timeline.spans[1].start_ms, 5000);

    let truncated = document.replace(
        r#"<p begin="5s" end="7s"><span begin="0s" end="1s">光</span></p>"#,
        r#"<p begin="5s" end="7s">光</p>"#,
    );
    let parsed = parse_ttml(&truncated, Some(8000)).unwrap();
    assert!(parsed.timeline.is_none());
    assert_eq!(parsed.display.format, LyricsFormat::Lrc);
    assert_eq!(parsed.display.lines.len(), 2);
}

#[test]
fn projection_preserves_only_explicit_unicode_words_and_auxiliary_layers() {
    use super::super::presentation::Presentation;
    let src = song(
        r#"
 <p m:role="x-section">Synthetic refrain</p>
 <p begin="1s" end="3s">
   <span begin="0s" end="0.5s">🎵</span>
   <span begin="1s" end="1.5s" xmlns:s="http://www.w3.org/ns/ttml#styling">星<span s:ruby="text">ほし</span></span>
   <span m:role="romanization" xml:lang="ja-Latn">hoshi</span>
 </p>
 <p begin="1s" end="3s" m:role="translation" xml:lang="en">star</p>
 "#,
    );
    let ttml = parse_ttml(&src, Some(5000)).unwrap();
    let view = Presentation::new(&ttml.display, ttml.timeline.as_ref(), Some(&ttml));
    let json = serde_json::to_value(view).unwrap();
    let row = &json["rows"]["0"];
    assert_eq!(row["sections"][0], "Synthetic refrain");
    assert_eq!(ttml.display.lines[0].text, "🎵 星");
    assert_eq!(row["words"][1]["from"], 3);
    assert_eq!(row["words"][1]["reading"], "ほし");
    assert_eq!(row["annotations"][0]["kind"], "romanization");
    assert_eq!(row["annotations"][1]["text"], "star");
    let incomplete =
        song(r#"<p begin="1s" end="3s"><span begin="0s">No authored word end</span></p>"#);
    assert!(parse_ttml(&incomplete, Some(5000))
        .unwrap()
        .timeline
        .is_none());
}

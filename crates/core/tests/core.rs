use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use brtlyrics_core::TrackInfo;
use brtlyrics_core::lrc::parse_lrc;
use brtlyrics_core::lrclib::LrclibClient;
use brtlyrics_core::lyrics::LyricsResolver;
use brtlyrics_core::paragraphs::{get_word_weight, package_lyrics};
use brtlyrics_core::shared::{compact_cjk_spaces, normalize_target_lang, http_client};
use brtlyrics_core::textmodes::{TextModeEndpoints, TextModeTransformer, detect_language, romanize_text};
use brtlyrics_core::ttml::parse_ttml;

struct MockResponse {
    status: u16,
    content_type: &'static str,
    extra_headers: Vec<(&'static str, &'static str)>,
    body: String,
}

impl MockResponse {
    fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "application/json",
            extra_headers: Vec::new(),
            body: body.into(),
        }
    }

    fn status_only(status: u16) -> Self {
        Self::json(status, "{}")
    }
}

async fn start_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<(String, String)>>>)
where
    F: Fn(&str, &str) -> MockResponse + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_bg = Arc::clone(&seen);
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen_bg = Arc::clone(&seen_bg);
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end;
                loop {
                    let n = match stream.read(&mut chunk).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_len = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while buf.len() - header_end < content_len {
                    let n = match stream.read(&mut chunk).await {
                        Ok(n) if n > 0 => n,
                        _ => break,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                }
                let req_line = head.lines().next().unwrap_or("");
                let target = req_line.split_whitespace().nth(1).unwrap_or("/");
                let body = String::from_utf8_lossy(&buf[header_end..header_end + content_len.min(buf.len() - header_end)]).to_string();
                seen_bg.lock().unwrap().push((target.to_string(), body.clone()));

                let resp = handler(target, &body);
                let reason = match resp.status {
                    200 => "OK",
                    403 => "Forbidden",
                    404 => "Not Found",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let mut raw = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    resp.status,
                    reason,
                    resp.content_type,
                    resp.body.len()
                );
                for (k, v) in resp.extra_headers {
                    raw.push_str(&format!("{k}: {v}\r\n"));
                }
                raw.push_str("\r\n");
                raw.push_str(&resp.body);
                let _ = stream.write_all(raw.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}"), seen)
}

#[test]
fn parse_lrc_offsets_repeats_breaks_cjk_and_malformed() {
    assert_eq!(parse_lrc("[offset:+1500]\n[00:10.00]hi").lines[0].timems, 8500);
    assert_eq!(parse_lrc("[00:10.00]hi\n[offset:+1500]").lines[0].timems, 8500);

    let off_repeat = parse_lrc("[offset:+5000]\n[00:02.00][00:10.00]<00:02.00>hi <00:03.00>there").lines;
    assert_eq!(off_repeat[1].timems, 5000);
    let times: Vec<u64> = off_repeat[1].timedwords.as_ref().unwrap().iter().map(|w| w.timems).collect();
    assert_eq!(times, vec![5000, 6000]);

    let chorus_break = parse_lrc("[00:10.00][01:10.00]chorus\n[00:15.00]\n[01:15.00]").lines;
    assert_eq!(chorus_break[0].endtimems, 15000);
    assert_eq!(chorus_break[1].endtimems, 75000);

    let cjk = &parse_lrc("[00:10.00]<00:10.00>愛<00:10.40>し<00:10.80>て<00:11.20>る").lines[0];
    assert_eq!(cjk.timedwords.as_ref().unwrap().len(), 4);
    assert_eq!(cjk.endtimems, 11200);

    let glued = &parse_lrc("[00:10.00]<00:10.00>fore<00:10.60>ver<00:11.40>more").lines[0];
    assert_eq!(glued.timedwords.as_ref().unwrap()[0].text, "forevermore");
    assert_eq!(glued.endtimems, 11400);

    assert!(!parse_lrc("[00:60.00]bad").synced);
    assert_eq!(parse_lrc("[00:10.1234]good").lines[0].timems, 10123);
    assert_eq!(parse_lrc("[00:10.00]<00:10.00>v1: hello").lines[0].text, "hello");
    assert_eq!(parse_lrc("[00:10.00]♪").lines.len(), 0);
    assert_eq!(parse_lrc("[00:00.00]🎶\n[00:06.71]first\n[00:09.00]second").lines[0].timems, 6710);
    assert_eq!(parse_lrc("[00:10.00]🎵🎼").lines.len(), 0);
    assert_eq!(parse_lrc("\u{feff}[00:01.00]bom ok").lines[0].text, "bom ok");
}

#[test]
fn package_lyrics_downgrade_breaks_orphans_coarse_and_weights() {
    let single = package_lyrics("sidecar", &parse_lrc("[00:05.00]only one line"), 0).unwrap();
    assert!(!single.synced);
    assert_eq!(single.wordsynced, Some(false));
    assert_eq!(single.paragraphs[0].startms, 0);
    assert_eq!(single.paragraphs[0].words[0].timems, 0);

    let same_ts = package_lyrics("t", &parse_lrc("[00:10.00]oh my god yeah\n[00:10.00]next"), 0).unwrap();
    assert!(same_ts.paragraphs[0].words.iter().all(|w| w.timems == 10000));

    let short_gap = package_lyrics("t", &parse_lrc("[00:10.00]I know\n[00:20.00]next"), 0).unwrap();
    assert_eq!(short_gap.paragraphs.len(), 2);
    assert!(short_gap.paragraphs[0].lines.as_ref().unwrap()[0].vocalendms <= 11100);

    let with_break = package_lyrics("lrclib", &parse_lrc("[00:48.48]stress relief\n[00:53.26]\n[01:02.18]again"), 0).unwrap();
    assert_eq!(with_break.paragraphs[0].endms, 53260);
    assert_eq!(with_break.paragraphs[0].words[0].timems, 48480);
    assert!(with_break.paragraphs[0].words[1].timems > 48480);

    let elrc = package_lyrics("embedded", &parse_lrc("[00:10.00]<00:10.00>hold <00:13.00>me\n[00:15.00]<00:15.00>now"), 0).unwrap();
    let elrc_times: Vec<u64> = elrc.paragraphs[0].words.iter().map(|w| w.timems).collect();
    assert_eq!(elrc_times, vec![10000, 13000, 15000]);

    let pickup = package_lyrics("t", &parse_lrc("[00:10.00]first\n\n[00:10.50]<00:09.00>pickup"), 0).unwrap();
    assert!(pickup.paragraphs[1].startms >= pickup.paragraphs[0].startms);

    let orphan = package_lyrics(
        "lrclib",
        &parse_lrc("[00:10.00]When you say you love me, that make me crazy\n[00:13.00]Haha\n[00:14.00]Don't go look at me with that look in your eye"),
        0,
    )
    .unwrap();
    assert!(orphan.paragraphs.iter().all(|p| p.words.len() > 1));

    let standalone = package_lyrics(
        "lrclib",
        &parse_lrc("[00:10.00]first full lyric line here\n[00:20.00]Discord!\n[00:30.00]second full lyric line here"),
        0,
    )
    .unwrap();
    assert_eq!(standalone.paragraphs.len(), 3);
    assert_eq!(standalone.paragraphs[1].words[0].text, "Discord!");

    let coarse = package_lyrics("embedded", &parse_lrc("[00:09.00]a\n[00:11.00]b\n[00:17.00]c\n[00:20.00]d"), 0).unwrap();
    let precise = package_lyrics("ttml", &parse_lrc("[00:09.69]a\n[00:11.27]b\n[00:16.66]c\n[00:20.18]d"), 0).unwrap();
    assert_eq!(coarse.coarsesynced, Some(true));
    assert_eq!(precise.coarsesynced, Some(false));

    assert_eq!(get_word_weight("café"), 2);
    assert_eq!(get_word_weight("time"), 1);
    assert_eq!(get_word_weight("..."), 1);
}

#[test]
fn parse_ttml_spans_glue_bg_br_unsorted_units_and_duration() {
    let word_xml = r#"<tt><body><div begin="1.0" end="5.0"><p begin="1.000" end="3.500"><span begin="1.000" end="1.250">long</span> <span begin="1.500" end="2.000">ba</span><span begin="2.000" end="3.500">by</span> <span ttm:role="x-bg"><span begin="1.600" end="3.000">(bg echo)</span></span></p></div><div><p begin="4.000" end="5.000"><span begin="4.000" end="4.400">愛</span><span begin="4.400" end="4.900">し</span></p></div></body></tt>"#;
    let parsed = parse_ttml(word_xml, 10000);
    assert!(parsed.synced);
    assert_eq!(parsed.lines.len(), 2);
    assert_eq!(parsed.lines[0].text, "long baby");
    let times: Vec<u64> = parsed.lines[0].timedwords.as_ref().unwrap().iter().map(|w| w.timems).collect();
    assert_eq!(times, vec![1000, 1500]);
    assert_eq!(parsed.lines[0].endtimems, 3500);
    assert!(parsed.lines[1].blankbefore);
    assert_eq!(parsed.lines[1].timedwords.as_ref().unwrap().len(), 2);

    let line_xml = r#"<tt><body dur="3:00.000"><div><p begin="10.500" end="13.250">hello &amp; world</p><p begin="14.000" end="16.000">second</p></div></body></tt>"#;
    let line_parsed = parse_ttml(line_xml, 180000);
    assert_eq!(line_parsed.lines[0].text, "hello & world");
    assert!(line_parsed.lines[0].timedwords.is_none());
    assert_eq!(line_parsed.lines[0].endtimems, 13250);
    assert_eq!(parse_ttml(line_xml, 60000).lines.len(), 0);

    let br_xml = r#"<tt><body><div><p begin="1.0" end="4.0">hello<br/>world</p><p begin="5.0" end="7.0">next</p></div></body></tt>"#;
    assert_eq!(parse_ttml(br_xml, 10000).lines[0].text, "hello world");

    let unsorted_xml = r#"<tt><body><div><p begin="10.0" end="12.0">late</p></div><div><p begin="2.0" end="4.0">early</p></div></body></tt>"#;
    let unsorted = parse_ttml(unsorted_xml, 20000);
    assert_eq!(unsorted.lines[0].text, "early");
    assert!(!unsorted.lines[0].blankbefore);

    let unit_xml = r#"<tt><body><div><p begin="1.5s" end="3.5s">one</p><p begin="4500ms" end="6000ms">two</p></div></body></tt>"#;
    let units = parse_ttml(unit_xml, 10000);
    assert_eq!(units.lines.len(), 2);
    assert_eq!(units.lines[0].timems, 1500);
    assert_eq!(units.lines[1].timems, 4500);
}

#[tokio::test]
async fn lrclib_dakuten_dedup_bounds_reupload_wrong_artist_and_429() {
    let queue: Arc<Mutex<VecDeque<MockResponse>>> = Arc::new(Mutex::new(VecDeque::new()));
    let q_bg = Arc::clone(&queue);
    let (base, seen) = start_mock_server(move |_, _| q_bg.lock().unwrap().pop_front().unwrap()).await;
    let http = http_client();
    let mut lrclib = LrclibClient::new(base);

    // 1. Japanese dakuten stays distinct
    queue.lock().unwrap().extend([
        MockResponse::status_only(404),
        MockResponse::json(200, r#"[
            {"trackName":"か","artistName":"Art","duration":180,"syncedLyrics":"[00:01.00]unvoiced\n[00:02.00]line"},
            {"trackName":"が","artistName":"Art","duration":180,"syncedLyrics":"[00:01.00]voiced\n[00:02.00]line"}
        ]"#),
    ]);
    let ja = lrclib.fetch_lyrics(&http, &TrackInfo { id: "1".into(), title: "が".into(), artist: "Art".into(), album: "".into(), filepath: None }, 180_000).await.unwrap();
    assert_eq!(ja.paragraphs[0].words[0].text, "voiced");

    // 2. Duplicate tokens & unparseable top synced
    queue.lock().unwrap().extend([
        MockResponse::status_only(404),
        MockResponse::json(200, r#"[
            {"trackName":"love you now","artistName":"Other","duration":180,"syncedLyrics":"[00:01.00]wrong\n[00:02.00]dup"},
            {"trackName":"love love love","artistName":"Art","duration":180,"syncedLyrics":"no stamps here"},
            {"trackName":"love love love","artistName":"Art","duration":180,"syncedLyrics":"[00:01.00]good\n[00:05.00]match"}
        ]"#),
    ]);
    let dup = lrclib.fetch_lyrics(&http, &TrackInfo { id: "2".into(), title: "love love love (vocal: gregor)".into(), artist: "Art".into(), album: "".into(), filepath: None }, 180_000).await.unwrap();
    assert_eq!(dup.paragraphs[0].words[0].text, "good");

    // 3. Reject out-of-range synced timestamps and poisoned plainLyrics
    queue.lock().unwrap().extend([
        MockResponse::json(200, r#"{"trackName":"Mind Test","artistName":"Art","duration":170,"syncedLyrics":"[00:00.74]reversed\n[06:05.80]too late","plainLyrics":"reversed\ntoo late"}"#),
        MockResponse::json(200, r#"[
            {"trackName":"Mind Test","artistName":"Art","duration":170,"syncedLyrics":"[02:52.96]after end\n[06:05.86]way late","plainLyrics":"after end\nway late"},
            {"trackName":"Mind Test","artistName":"Art","duration":170,"syncedLyrics":"[00:03.00]good start\n[02:45.00]good end"}
        ]"#),
    ]);
    let bounded = lrclib.fetch_lyrics(&http, &TrackInfo { id: "3".into(), title: "Mind Test".into(), artist: "Art".into(), album: "".into(), filepath: None }, 170_000).await.unwrap();
    assert_eq!(bounded.paragraphs[0].words[0].text, "good");

    // 4. Re-upload title matches only on tight duration and matching modifiers
    queue.lock().unwrap().extend([
        MockResponse::status_only(404),
        MockResponse::json(200, "[]"),
        MockResponse::json(200, "[]"),
        MockResponse::json(200, r#"[
            {"trackName":"Mind Edit by Cool Band (Live)","artistName":"Uploader","duration":170,"syncedLyrics":"[00:01.00]wrong live\n[00:05.00]end"},
            {"trackName":"Mind Edit by Cool Band Lyrics (no reverse)","artistName":"Uploader","duration":171,"syncedLyrics":"[00:03.00]forward line\n[02:46.00]final line"}
        ]"#),
    ]);
    let reup = lrclib.fetch_lyrics(&http, &TrackInfo { id: "4".into(), title: "Mind Edit".into(), artist: "Cool Band".into(), album: "".into(), filepath: None }, 170_000).await.unwrap();
    assert_eq!(reup.paragraphs[0].words[0].text, "forward");

    // 5. Reject unrelated artist for 1-word title including 1-token substring artist
    queue.lock().unwrap().extend([
        MockResponse::status_only(404),
        MockResponse::json(200, r#"[
            {"trackName":"Home","artistName":"Completely Different Band","duration":185,"syncedLyrics":"[00:01.00]wrong\n[00:05.00]oops"},
            {"trackName":"Home","artistName":"Nat King Cole","duration":180,"syncedLyrics":"[00:01.00]king\n[00:05.00]oops"}
        ]"#),
        MockResponse::json(200, "[]"),
        MockResponse::json(200, "[]"),
    ]);
    assert!(lrclib.fetch_lyrics(&http, &TrackInfo { id: "5".into(), title: "Home".into(), artist: "King".into(), album: "".into(), filepath: None }, 180_000).await.is_none());

    // 6. Reject re-upload whose album carries a mismatched modifier
    queue.lock().unwrap().extend([
        MockResponse::status_only(404),
        MockResponse::json(200, "[]"),
        MockResponse::json(200, "[]"),
        MockResponse::json(200, r#"[
            {"trackName":"Cool Song by Real Artist","albumName":"Cool Song (Live)","artistName":"Uploader","duration":180,"syncedLyrics":"[00:01.00]live\n[00:05.00]oops"}
        ]"#),
    ]);
    assert!(lrclib.fetch_lyrics(&http, &TrackInfo { id: "6".into(), title: "Cool Song".into(), artist: "Real Artist".into(), album: "".into(), filepath: None }, 180_000).await.is_none());

    // 7. 429 stops remaining fallback searches immediately
    let before = seen.lock().unwrap().len();
    queue.lock().unwrap().push_back(MockResponse {
        status: 429,
        content_type: "application/json",
        extra_headers: vec![("retry-after", "1")],
        body: "{}".into(),
    });
    let limited = lrclib.fetch_lyrics(&http, &TrackInfo { id: "7".into(), title: "RateTest".into(), artist: "Art".into(), album: "".into(), filepath: None }, 180_000).await.unwrap();
    assert_eq!(limited.ratelimited, Some(true));
    assert_eq!(seen.lock().unwrap().len() - before, 1);
}

#[tokio::test]
async fn textmodes_romaji_cjk_targets_held_words_parity_and_403() {
    assert_eq!(romanize_text("ㅋㅋㅋ"), "kkk");
    assert_eq!(romanize_text("ｱｲｳ"), "aiu");
    assert_eq!(romanize_text("シェ ジェ チェ ヴァ ツァ"), "she je che va tsa");
    assert_eq!(romanize_text("あっっ"), "a");
    assert_eq!(detect_language("안녕 あ"), Some("ko"));
    assert_eq!(compact_cjk_spaces("東 京 の 夜"), "東京の夜");
    assert_eq!(compact_cjk_spaces("日 々"), "日々");
    assert_eq!(compact_cjk_spaces("안녕 친구야"), "안녕 친구야");
    assert_eq!(normalize_target_lang("zh-cn"), "zh-CN");
    assert_eq!(normalize_target_lang("mni-mtei"), "mni-Mtei");
    assert_eq!(normalize_target_lang("en&foo=1"), "en");
    assert_eq!(normalize_target_lang(""), "en");

    let (base, seen) = start_mock_server(|target, body| {
        if target.starts_with("/google") {
            if target.contains("tl=id") && body.contains("hello+baby") {
                return MockResponse::json(200, r#"[[["halo sayang\n◆\naku mencintaimu"]]]"#);
            }
            if target.contains("tl=ja") && body.contains("hello+baby") {
                return MockResponse::json(200, r#"[[["やあベイビー\n◆\n愛してる"]]]"#);
            }
            if body.contains("Texas") {
                return MockResponse::json(200, r#"[[["Tolong, aku ingin menahannya seperti yang mereka lakukan di Texas\n◆\nIntuisi LoveGame, mainkan kartu"]]]"#);
            }
            if body.contains("glue+onto+you") {
                return MockResponse::json(200, r#"[[["Dengan menempelkannya pada Anda\n◆\nberikutnya"]]]"#);
            }
            if target.contains("dt=rm") {
                return MockResponse::json(200, r#"[[["Tokyo night\n◆\nnext"],[null,null,null,"tōkyō no yoru\n◆\ntsugi"]]]"#);
            }
            if body.contains("403check") {
                return MockResponse::status_only(403);
            }
            return MockResponse::status_only(500);
        }
        if target.starts_with("/mymemory") {
            if target.contains("autodetect") {
                return MockResponse::json(200, r#"{"quotaFinished":false,"responseStatus":403,"responseDetails":"AUTH FAILURE","responseData":{"translatedText":""}}"#);
            }
            if target.contains("%0A") {
                return MockResponse::json(200, r#"{"quotaFinished":false,"responseStatus":200,"responseData":{"translatedText":"I&#39;m here &amp; waiting\nworld"}}"#);
            }
            return MockResponse::json(200, r#"{"quotaFinished":false,"responseStatus":200,"responseData":{"translatedText":"I&#39;m here &amp; waiting"}}"#);
        }
        MockResponse::status_only(500)
    })
    .await;

    let endpoints = TextModeEndpoints {
        google_url: format!("{base}/google"),
        mymemory_url: format!("{base}/mymemory"),
        kanjiapi_base: format!("{base}/kanji/"),
    };
    let http = http_client();
    let mut tm = TextModeTransformer::new(endpoints.clone());

    // non-distinct 403 must NOT succeed as English passthrough
    let id_pkg = package_lyrics("embedded", &parse_lrc("[00:01.00]Jangan coba\n[00:05.00]atur gaya"), 0).unwrap();
    let after_403 = tm.transform_lyrics(&http, "id-403", &id_pkg, "translation", "en").await;
    assert_eq!(after_403.paragraphs[0].words[0].text, "Jangan");

    // entity decoding + separate romaji/translation slots on same track
    let ko_pkg = package_lyrics("embedded", &parse_lrc("[00:01.00]안녕\n[00:05.00]세계"), 0).unwrap();
    let ko_rom = tm.transform_lyrics(&http, "ko-slots", &ko_pkg, "romaji", "en").await;
    let ko_tr = tm.transform_lyrics(&http, "ko-slots", &ko_pkg, "translation", "en").await;
    assert_eq!(ko_rom.textmode.as_deref(), Some("romaji"));
    let joined = ko_tr.paragraphs[0].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    assert_eq!(joined, "I'm here & waiting world");

    // simultaneous lines don't spill past firstms
    let simp = package_lyrics("embedded", &parse_lrc("[00:10.00]안녕\n[00:10.00]세계"), 0).unwrap();
    let sim_res = tm.transform_lyrics(&http, "sim-ko", &simp, "translation", "en").await;
    assert!(sim_res.paragraphs[0].words.iter().all(|w| w.timems == 10000));

    // held final word pins translated last word to real onset (75711ms)
    let held = package_lyrics(
        "ttml",
        &parse_lrc("[01:13.711]<01:13.711>By <01:13.991>the <01:14.220>glue <01:14.746>onto <01:15.711>you<01:19.162>\n[01:20.029]<01:20.029>next"),
        0,
    )
    .unwrap();
    let held_res = tm.transform_lyrics(&http, "held-word", &held, "translation", "id").await;
    let wlen = held_res.paragraphs[0].words.len();
    assert_eq!(held_res.paragraphs[0].words[wlen - 2].timems, 75711);

    // spaced word-synced CJK compacted before Google
    let cjk_sync = package_lyrics("ttml", &parse_lrc("[00:01.00]<00:01.00>東<00:01.30>京<00:01.60>の<00:01.90>夜\n[00:03.00]次"), 0).unwrap();
    let cjk_res = tm.transform_lyrics(&http, "cjk-compact", &cjk_sync, "romaji", "en").await;
    assert!(cjk_res.paragraphs[0].words.iter().any(|w| w.text.contains("tōkyō")));
    assert!(seen.lock().unwrap().iter().any(|(_, b)| b.contains("%E6%9D%B1%E4%BA%AC%E3%81%AE%E5%A4%9C")));

    // non-English target translates English lines and resets slot on target change
    let en_pkg = package_lyrics("embedded", &parse_lrc("[00:01.00]hello baby\n[00:05.00]I love you"), 0).unwrap();
    let id_res = tm.transform_lyrics(&http, "en-targets", &en_pkg, "translation", "id").await;
    assert_eq!(id_res.targetlang.as_deref(), Some("id"));
    assert_eq!(id_res.paragraphs[0].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), "halo sayang");
    assert_eq!(id_res.paragraphs[1].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), "aku mencintaimu");

    let ja_res = tm.transform_lyrics(&http, "en-targets", &en_pkg, "translation", "ja").await;
    assert_eq!(ja_res.targetlang.as_deref(), Some("ja"));
    assert_eq!(ja_res.paragraphs[0].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), "やあベイビー");

    // same-language Japanese targeting ja skips external calls
    let before_ja = seen.lock().unwrap().len();
    let ja_pkg = package_lyrics("embedded", &parse_lrc("[00:01.00]こんにちは\n[00:05.00]ありがとう"), 0).unwrap();
    let ja_same = tm.transform_lyrics(&http, "ja-same", &ja_pkg, "translation", "ja").await;
    assert_eq!(ja_same.targetlang.as_deref(), Some("ja"));
    assert_eq!(seen.lock().unwrap().len(), before_ja);

    // normal-length translated line with comma stays 1 paragraph (universal parity)
    let pfp = package_lyrics(
        "ttml",
        &parse_lrc("[00:24.00]I wanna hold 'em like they do in Texas, please\n[00:32.00]LoveGame intuition, play the cards"),
        0,
    )
    .unwrap();
    let pf_res = tm.transform_lyrics(&http, "pf-para", &pfp, "translation", "id").await;
    assert_eq!(pf_res.paragraphs.len(), pfp.paragraphs.len());

    // Google 403 preserves quotafinished when fallback also fails
    let mut tm403 = TextModeTransformer::new(endpoints);
    let g403_pkg = package_lyrics("embedded", &parse_lrc("[00:01.00]403check one\n[00:05.00]403check two"), 0).unwrap();
    let g403_res = tm403.transform_lyrics(&http, "g-403", &g403_pkg, "translation", "id").await;
    assert_eq!(g403_res.quotafinished, Some(true));
}

#[tokio::test]
async fn lyrics_resolver_upgrades_coarse_sidecar_and_preserves_precise_sidecar() {
    let (base, _) = start_mock_server(|target, _| {
        if target.starts_with("/boidu") {
            return MockResponse::json(
                200,
                r#"{"ttml":"<tt><body dur=\"60.000\"><div><p begin=\"9.690\" end=\"11.200\">one</p><p begin=\"11.270\" end=\"13.000\">two</p><p begin=\"16.660\" end=\"18.000\">three</p><p begin=\"20.180\" end=\"22.000\">four</p></div></body></tt>"}"#,
            );
        }
        MockResponse::status_only(404)
    })
    .await;

    let tmp_dir = std::env::temp_dir().join(format!("brtlyrics-rust-test-{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let coarse_audio = tmp_dir.join("coarse.flac");
    let precise_audio = tmp_dir.join("precise.flac");
    std::fs::write(tmp_dir.join("coarse.lrc"), "[00:09.00]one\n[00:11.00]two\n[00:17.00]three\n[00:20.00]four").unwrap();
    std::fs::write(tmp_dir.join("precise.lrc"), "[00:09.42]one\n[00:11.18]two\n[00:16.75]three\n[00:20.13]four").unwrap();

    let http = http_client();
    let mut resolver = LyricsResolver::new(format!("{base}/boidu"), format!("{base}/lrclib"));

    let coarse_res = resolver
        .get_lyrics_for_track(
            &http,
            &TrackInfo {
                id: "c1".into(),
                title: "Coarse".into(),
                artist: "Art".into(),
                album: "".into(),
                filepath: Some(coarse_audio.to_string_lossy().into_owned()),
            },
            60_000,
            true,
        )
        .await;
    assert_eq!(coarse_res.source.as_deref(), Some("ttml"));
    assert_eq!(coarse_res.paragraphs[0].startms, 9690);

    let precise_res = resolver
        .get_lyrics_for_track(
            &http,
            &TrackInfo {
                id: "p1".into(),
                title: "Precise".into(),
                artist: "Art".into(),
                album: "".into(),
                filepath: Some(precise_audio.to_string_lossy().into_owned()),
            },
            60_000,
            true,
        )
        .await;
    assert_eq!(precise_res.source.as_deref(), Some("sidecar"));
    assert_eq!(precise_res.paragraphs[0].startms, 9420);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn live_tracker_smoothing_gaps_cjk_and_transition_hold() {
    use brtlyrics_core::LyricsPayload;
    use brtlyrics_core::live::{IdleMode, LiveSnapshot, LiveTracker};
    use std::time::{Duration, Instant};

    let t0 = Instant::now();
    let mut tracker = LiveTracker::new();
    let ready = package_lyrics(
        "ttml",
        &parse_lrc("[00:01.00]<00:01.00>東<00:01.20>京<00:01.40>の<00:01.60>夜\n[00:10.00]next"),
        60_000,
    )
    .unwrap();

    tracker.apply_snapshot_at(
        LiveSnapshot {
            seq: 1,
            read_ms: 0,
            has_player: true,
            is_playing: true,
            position_ms: 2000,
            duration_ms: 60_000,
            precise: true,
            track_id: Some("t1".into()),
            title: "Song".into(),
            artist: "Art".into(),
            lyrics: Some(ready),
        },
        t0,
    );
    let d1 = tracker.display(t0, IdleMode::Note, 0).unwrap();
    assert_eq!(d1.text, "東京の夜");
    assert_eq!(d1.progress, Some(2000.0 / 60_000.0));

    // transition hold keeps previous ready lyrics while loading next mode
    tracker.apply_snapshot_at(
        LiveSnapshot {
            seq: 2,
            read_ms: 0,
            has_player: true,
            is_playing: true,
            position_ms: 2100,
            duration_ms: 60_000,
            precise: true,
            track_id: Some("t1".into()),
            title: "Song".into(),
            artist: "Art".into(),
            lyrics: Some(LyricsPayload::loading(Some("id".into()), Some("id".into()))),
        },
        t0 + Duration::from_millis(100),
    );
    let held = tracker
        .display(t0 + Duration::from_millis(100), IdleMode::Note, 0)
        .unwrap();
    assert_eq!(held.text, "東京の夜");
    assert!(held.transitioning);

    // 5s+ instrumental gap shows fallback symbol
    let gap = tracker
        .display(t0 + Duration::from_millis(4500), IdleMode::Dots, 0)
        .unwrap();
    assert_eq!(gap.text, "...");
    assert!(gap.single);

    // clearing player resets track state
    tracker.apply_snapshot_at(LiveSnapshot::no_player(3), t0 + Duration::from_secs(5));
    assert!(!tracker.has_player());
    assert!(tracker.display(t0 + Duration::from_secs(5), IdleMode::Title, 0).is_none());
}

#[cfg(feature = "tls-webpki-roots")]
#[test]
fn webpki_http_client_builds() {
    let _client = brtlyrics_core::shared::http_client_webpki();
}

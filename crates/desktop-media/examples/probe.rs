use brtlyrics_core::lyrics::LyricsResolver;
use brtlyrics_core::shared::http_client;
use brtlyrics_desktop_media::PlatformMedia;

#[tokio::main]
async fn main() {
    let mut media = PlatformMedia::new();
    let Some(snap) = media.read_active().await else {
        println!("no active player found");
        return;
    };
    println!(
        "player={} status={} pos={}ms dur={}ms precise={} read={}ms",
        snap.player,
        snap.status.as_str(),
        snap.position_ms,
        snap.duration_ms,
        snap.precise,
        snap.read_latency_ms
    );
    println!(
        "track: {} — {} (file={})",
        snap.track.title,
        snap.track.artist,
        snap.track.filepath.as_deref().unwrap_or("none")
    );

    let http = http_client();
    let mut resolver = LyricsResolver::default();
    let lyrics = resolver
        .get_lyrics_for_track(&http, &snap.track, snap.duration_ms, true)
        .await;
    println!(
        "lyrics: status={} source={:?} synced={} word={:?} coarse={:?} paras={}",
        lyrics.status,
        lyrics.source,
        lyrics.synced,
        lyrics.wordsynced,
        lyrics.coarsesynced,
        lyrics.paragraphs.len()
    );
    if let Some(p0) = lyrics.paragraphs.first() {
        let preview = p0
            .words
            .iter()
            .take(6)
            .map(|w| format!("{}@{}", w.text, w.timems))
            .collect::<Vec<_>>()
            .join(" ");
        println!("first paragraph: {preview}");
    }
}

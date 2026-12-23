//! Plain log lines on stderr: time, who, what. Never credentials.

pub fn line(who: &str, what: impl std::fmt::Display) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (h, m, s) = ((now / 3600) % 24, (now / 60) % 60, now % 60);
    eprintln!("{h:02}:{m:02}:{s:02}Z {who}: {what}");
}

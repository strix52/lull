//! The videos of one folder, in name order.

use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 6] = ["mp4", "mkv", "mov", "webm", "wmv", "m4v"];

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(extension)))
}

/// Read again for each change, so added and removed files count at once.
pub fn videos(folder: &Path) -> Vec<PathBuf> {
    let mut videos: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_video(path) && path.is_file())
        .collect();
    videos.sort_by_key(|path| path.to_string_lossy().to_lowercase());
    videos
}

/// The video after `current`, or the first when `current` is not in the list.
/// `None` when there is no other video.
pub fn next<'a>(videos: &'a [PathBuf], current: Option<&Path>) -> Option<&'a PathBuf> {
    let position = videos
        .iter()
        .position(|path| Some(path.as_path()) == current);
    let next = videos.get(position.map_or(0, |at| (at + 1) % videos.len()))?;
    (Some(next.as_path()) != current).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_wraps_and_skips_nothing_to_change_to() {
        let list = [PathBuf::from("a.mp4"), PathBuf::from("b.mp4")];
        assert_eq!(next(&list, Some(Path::new("a.mp4"))), Some(&list[1]));
        assert_eq!(next(&list, Some(Path::new("b.mp4"))), Some(&list[0]));
        assert_eq!(next(&list, Some(Path::new("gone.mp4"))), Some(&list[0]));
        assert_eq!(next(&list, None), Some(&list[0]));
        assert_eq!(next(&list[..1], Some(Path::new("a.mp4"))), None);
        assert_eq!(next(&[], Some(Path::new("a.mp4"))), None);
    }

    #[test]
    fn only_videos_count() {
        assert!(is_video(Path::new("a.MP4")));
        assert!(!is_video(Path::new("a.gif")));
        assert!(!is_video(Path::new("mp4")));
    }
}

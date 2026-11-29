use crate::downloader::{DownloadJob, Format};

/// High-level interpretation of the user's current stream selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMode {
    Empty,
    Single,
    Combine,
    Series,
}

/// Ordered stream tag state preserving the exact sequence in which the user tagged items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagState {
    ordered: Vec<usize>,
}

impl TagState {
    pub fn new() -> Self {
        Self {
            ordered: Vec::new(),
        }
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(pos) = self.ordered.iter().position(|&i| i == index) {
            self.ordered.remove(pos);
        } else {
            self.ordered.push(index);
        }
    }

    pub fn clear(&mut self) {
        self.ordered.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.ordered.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ordered.len()
    }

    pub fn contains(&self, index: usize) -> bool {
        self.ordered.contains(&index)
    }

    pub fn as_slice(&self) -> &[usize] {
        &self.ordered
    }
}

/// Resolved download plan produced from the format table and tag/focus state.
/// Feeds both the TUI preview bar and `[Enter]` execution so they never drift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionPlan {
    pub mode: SelectionMode,
    pub jobs: Vec<DownloadJob>,
    /// Pairs of `(format_index, 1-based series step)` for `SEL` column badges in Series mode.
    pub series_badges: Vec<(usize, usize)>,
    /// Optional format index of a single shared audio track paired onto multiple `VID` streams.
    pub shared_audio_index: Option<usize>,
}

impl SelectionPlan {
    pub fn badge_for(&self, format_index: usize) -> Option<usize> {
        self.series_badges
            .iter()
            .find(|&&(idx, _)| idx == format_index)
            .map(|&(_, step)| step)
    }
}

fn format_single_job(fmt: &Format) -> DownloadJob {
    if fmt.is_video() && !fmt.is_muxed() {
        DownloadJob::new(
            format!("{}+ba", fmt.format_id),
            false,
            format!("{} {} (#{}+ba)", fmt.res_clean(), fmt.vcodec_clean(), fmt.format_id),
        )
    } else if fmt.is_muxed() {
        DownloadJob::new(
            fmt.format_id.clone(),
            false,
            format!("{} {} (#{})", fmt.res_clean(), fmt.vcodec_clean(), fmt.format_id),
        )
    } else {
        DownloadJob::new(
            fmt.format_id.clone(),
            true,
            format!("{} (#{})", fmt.acodec_with_lang(), fmt.format_id),
        )
    }
}

fn format_paired_job(video: &Format, audio: &Format) -> DownloadJob {
    DownloadJob::new(
        format!("{}+{}", video.format_id, audio.format_id),
        false,
        format!(
            "{} {} + {} ({}+{})",
            video.res_clean(),
            video.vcodec_clean(),
            audio.acodec_with_lang(),
            video.format_id,
            audio.format_id
        ),
    )
}

/// Pure Selection Resolver: maps ordered tagged indices (or the focused row when untagged)
/// into a deterministic `SelectionPlan` (Single, Combine, or Series).
///
/// Rules:
/// - Untagged: focused row becomes a `Single` job (`VID` -> `<id>+ba`, `MUX` -> `<id>`, `AUD` -> `<id>` audio-only).
/// - 1 `VID` + 1 `AUD` (no other streams): `Combine` into a single merged `<vid>+<aud>` job.
/// - 1 stream tagged alone: `Single` job.
/// - `N` videos + `0` audio (`N >= 2`): `Series` in tag order (`VID` -> `<id>+ba`, `MUX` -> `<id>`).
/// - `N` videos + `1` audio (`N >= 2` with at least 1 `VID`): `Series` in tag order where the single `AUD`
///   pairs onto every `VID` (`<vid>+<aud>`), while any `MUX` downloads as-is.
/// - `2+` audios (alone or alongside videos): `Series` in tag order where each `AUD` becomes a standalone
///   audio-only job (`is_audio = true`), each `VID` gets `+ba`, and each `MUX` downloads as-is.
pub fn resolve_selection(
    formats: &[Format],
    tagged: &[usize],
    focused: Option<usize>,
) -> SelectionPlan {
    // Filter out any out-of-bounds indices defensively
    let valid_tags: Vec<usize> = tagged
        .iter()
        .copied()
        .filter(|&idx| idx < formats.len())
        .collect();

    if valid_tags.is_empty() {
        return match focused.and_then(|idx| formats.get(idx)) {
            Some(fmt) => SelectionPlan {
                mode: SelectionMode::Single,
                jobs: vec![format_single_job(fmt)],
                series_badges: Vec::new(),
                shared_audio_index: None,
            },
            None => SelectionPlan {
                mode: SelectionMode::Empty,
                jobs: Vec::new(),
                series_badges: Vec::new(),
                shared_audio_index: None,
            },
        };
    }

    if valid_tags.len() == 1 {
        let fmt = &formats[valid_tags[0]];
        return SelectionPlan {
            mode: SelectionMode::Single,
            jobs: vec![format_single_job(fmt)],
            series_badges: Vec::new(),
            shared_audio_index: None,
        };
    }

    let vid_indices: Vec<usize> = valid_tags
        .iter()
        .copied()
        .filter(|&i| formats[i].is_video() && !formats[i].is_muxed())
        .collect();
    let mux_indices: Vec<usize> = valid_tags
        .iter()
        .copied()
        .filter(|&i| formats[i].is_muxed())
        .collect();
    let aud_indices: Vec<usize> = valid_tags
        .iter()
        .copied()
        .filter(|&i| formats[i].is_audio_only())
        .collect();

    // Exact 1 VID + 1 AUD (no MUX) -> Combine into a single merged download
    if vid_indices.len() == 1 && mux_indices.is_empty() && aud_indices.len() == 1 {
        let job = format_paired_job(&formats[vid_indices[0]], &formats[aud_indices[0]]);
        return SelectionPlan {
            mode: SelectionMode::Combine,
            jobs: vec![job],
            series_badges: Vec::new(),
            shared_audio_index: None,
        };
    }

    // Series mode: determine whether a single AUD acts as shared audio for tagged VIDs
    let shared_audio_idx = if aud_indices.len() == 1 && !vid_indices.is_empty() {
        Some(aud_indices[0])
    } else {
        None
    };

    let mut jobs = Vec::new();
    let mut series_badges = Vec::new();

    for &idx in &valid_tags {
        if Some(idx) == shared_audio_idx {
            continue;
        }
        let fmt = &formats[idx];
        let job = if fmt.is_video() && !fmt.is_muxed() {
            if let Some(a_idx) = shared_audio_idx {
                format_paired_job(fmt, &formats[a_idx])
            } else {
                format_single_job(fmt)
            }
        } else {
            format_single_job(fmt)
        };

        let step = jobs.len() + 1;
        jobs.push(job);
        series_badges.push((idx, step));
    }

    SelectionPlan {
        mode: SelectionMode::Series,
        jobs,
        series_badges,
        shared_audio_index: shared_audio_idx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_vid(id: &str, height: u32, vcodec: &str) -> Format {
        Format {
            format_id: id.to_string(),
            ext: "mp4".to_string(),
            height: Some(height),
            vcodec: Some(vcodec.to_string()),
            acodec: Some("none".to_string()),
            ..Default::default()
        }
    }

    fn mk_mux(id: &str, height: u32) -> Format {
        Format {
            format_id: id.to_string(),
            ext: "mp4".to_string(),
            height: Some(height),
            vcodec: Some("avc1.42001E".to_string()),
            acodec: Some("mp4a.40.2".to_string()),
            ..Default::default()
        }
    }

    fn mk_aud(id: &str, acodec: &str) -> Format {
        Format {
            format_id: id.to_string(),
            ext: "webm".to_string(),
            vcodec: Some("none".to_string()),
            acodec: Some(acodec.to_string()),
            ..Default::default()
        }
    }

    fn sample_formats() -> Vec<Format> {
        vec![
            mk_vid("401", 2160, "av01.0.12M.08"), // 0: 4K AV1
            mk_vid("313", 2160, "vp09.00.50.08"), // 1: 4K VP9
            mk_vid("137", 1080, "avc1.640028"),   // 2: 1080p H.264
            mk_mux("18", 360),                    // 3: 360p MUX
            mk_aud("251", "opus"),                // 4: Opus AUD
            mk_aud("140", "mp4a.40.2"),           // 5: AAC AUD
        ]
    }

    #[test]
    fn test_tag_state_preserves_order_and_clears() {
        let mut tags = TagState::new();
        tags.toggle(1);
        tags.toggle(0);
        tags.toggle(4);
        assert_eq!(tags.as_slice(), &[1, 0, 4]);

        tags.toggle(0);
        assert_eq!(tags.as_slice(), &[1, 4]);

        tags.clear();
        assert!(tags.is_empty());
    }

    #[test]
    fn test_untagged_focus_single_video_mux_and_audio() {
        let fmts = sample_formats();

        let p_vid = resolve_selection(&fmts, &[], Some(0));
        assert_eq!(p_vid.mode, SelectionMode::Single);
        assert_eq!(p_vid.jobs.len(), 1);
        assert_eq!(p_vid.jobs[0].format_spec, "401+ba");
        assert!(!p_vid.jobs[0].is_audio);

        let p_mux = resolve_selection(&fmts, &[], Some(3));
        assert_eq!(p_mux.mode, SelectionMode::Single);
        assert_eq!(p_mux.jobs[0].format_spec, "18");
        assert!(!p_mux.jobs[0].is_audio);

        let p_aud = resolve_selection(&fmts, &[], Some(4));
        assert_eq!(p_aud.mode, SelectionMode::Single);
        assert_eq!(p_aud.jobs[0].format_spec, "251");
        assert!(p_aud.jobs[0].is_audio);
    }

    #[test]
    fn test_one_vid_and_one_aud_combines_into_single_job() {
        let fmts = sample_formats();
        let plan = resolve_selection(&fmts, &[0, 4], Some(0));
        assert_eq!(plan.mode, SelectionMode::Combine);
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].format_spec, "401+251");
        assert!(!plan.jobs[0].is_audio);
        assert!(plan.series_badges.is_empty());
    }

    #[test]
    fn test_multiple_vids_auto_series_in_tag_order() {
        let fmts = sample_formats();
        // Tagged 313 first, then 401 -> must preserve 313 then 401
        let plan = resolve_selection(&fmts, &[1, 0], Some(0));
        assert_eq!(plan.mode, SelectionMode::Series);
        assert_eq!(plan.jobs.len(), 2);
        assert_eq!(plan.jobs[0].format_spec, "313+ba");
        assert_eq!(plan.jobs[1].format_spec, "401+ba");
        assert_eq!(plan.badge_for(1), Some(1));
        assert_eq!(plan.badge_for(0), Some(2));
        assert_eq!(plan.shared_audio_index, None);
    }

    #[test]
    fn test_multiple_vids_plus_one_aud_shares_audio_and_keeps_mux_as_is() {
        let fmts = sample_formats();
        // Tagged: 401 (VID), 18 (MUX), 313 (VID), 251 (AUD)
        let plan = resolve_selection(&fmts, &[0, 3, 1, 4], Some(0));
        assert_eq!(plan.mode, SelectionMode::Series);
        assert_eq!(plan.shared_audio_index, Some(4));
        assert_eq!(plan.jobs.len(), 3);
        assert_eq!(plan.jobs[0].format_spec, "401+251");
        assert_eq!(plan.jobs[1].format_spec, "18");
        assert_eq!(plan.jobs[2].format_spec, "313+251");
        assert_eq!(plan.badge_for(0), Some(1));
        assert_eq!(plan.badge_for(3), Some(2));
        assert_eq!(plan.badge_for(1), Some(3));
        assert_eq!(plan.badge_for(4), None);
    }

    #[test]
    fn test_multiple_audios_download_as_standalone_audio_jobs() {
        let fmts = sample_formats();
        // 2 audios alone
        let plan_a = resolve_selection(&fmts, &[4, 5], Some(4));
        assert_eq!(plan_a.mode, SelectionMode::Series);
        assert_eq!(plan_a.jobs.len(), 2);
        assert_eq!(plan_a.jobs[0].format_spec, "251");
        assert!(plan_a.jobs[0].is_audio);
        assert_eq!(plan_a.jobs[1].format_spec, "140");
        assert!(plan_a.jobs[1].is_audio);

        // 2 vids + 2 audios -> vids get +ba, audios stay standalone (no N x M explosion)
        let plan_mixed = resolve_selection(&fmts, &[0, 4, 1, 5], Some(0));
        assert_eq!(plan_mixed.mode, SelectionMode::Series);
        assert_eq!(plan_mixed.shared_audio_index, None);
        assert_eq!(plan_mixed.jobs.len(), 4);
        assert_eq!(plan_mixed.jobs[0].format_spec, "401+ba");
        assert!(!plan_mixed.jobs[0].is_audio);
        assert_eq!(plan_mixed.jobs[1].format_spec, "251");
        assert!(plan_mixed.jobs[1].is_audio);
        assert_eq!(plan_mixed.jobs[2].format_spec, "313+ba");
        assert!(!plan_mixed.jobs[2].is_audio);
        assert_eq!(plan_mixed.jobs[3].format_spec, "140");
        assert!(plan_mixed.jobs[3].is_audio);
    }

    #[test]
    fn test_mux_plus_audio_downloads_both_in_series() {
        let fmts = sample_formats();
        let plan = resolve_selection(&fmts, &[3, 4], Some(3));
        assert_eq!(plan.mode, SelectionMode::Series);
        assert_eq!(plan.jobs.len(), 2);
        assert_eq!(plan.jobs[0].format_spec, "18");
        assert!(!plan.jobs[0].is_audio);
        assert_eq!(plan.jobs[1].format_spec, "251");
        assert!(plan.jobs[1].is_audio);
    }
}

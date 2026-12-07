use crate::model::{Project, Tick};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_DURATION: Tick = 150;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transitions {
    pub fade_in: Tick,
    pub fade_out: Tick,
    /// Total duration, centered on the cut to the next clip.
    pub crossfade: Tick,
    /// Sound only, independent of the picture fades and of crossfades.
    pub audio_fade_in: Tick,
    pub audio_fade_out: Tick,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    FadeIn,
    FadeOut,
    Crossfade,
    AudioFadeIn,
    AudioFadeOut,
}
impl Kind {
    pub fn audio(self) -> bool {
        matches!(self, Kind::AudioFadeIn | Kind::AudioFadeOut)
    }
}
impl Transitions {
    pub fn get(self, kind: Kind) -> Tick {
        match kind {
            Kind::FadeIn => self.fade_in,
            Kind::FadeOut => self.fade_out,
            Kind::Crossfade => self.crossfade,
            Kind::AudioFadeIn => self.audio_fade_in,
            Kind::AudioFadeOut => self.audio_fade_out,
        }
    }
}

/// Durations never cover the same frames. Crossfades occupy at most half of each
/// neighboring clip, keeping chained joins valid even on very short segments.
pub fn reconcile(project: &mut Project) {
    let count = project.clips.len();
    for i in 0..count {
        let max = if i + 1 < count {
            project.clips[i]
                .duration
                .min(project.clips[i + 1].duration)
                .min(MAX_DURATION)
        } else {
            0
        };
        let t = &mut project.clips[i].transitions;
        t.crossfade = t.crossfade.clamp(0, max);
        if t.crossfade < 2 {
            t.crossfade = 0;
        }
    }
    for i in 0..count {
        let incoming = if i > 0 {
            project.clips[i - 1].transitions.crossfade
        } else {
            0
        };
        let duration = project.clips[i].duration;
        let t = &mut project.clips[i].transitions;
        if incoming > 0 {
            t.fade_in = 0;
        }
        if t.crossfade > 0 {
            t.fade_out = 0;
        }
        let budget = duration - (incoming - incoming / 2) - t.crossfade / 2;
        t.fade_in = t.fade_in.clamp(0, budget.min(MAX_DURATION));
        t.fade_out = t.fade_out.clamp(0, (budget - t.fade_in).min(MAX_DURATION));
        t.audio_fade_in = t.audio_fade_in.clamp(0, duration.min(MAX_DURATION));
        t.audio_fade_out = t
            .audio_fade_out
            .clamp(0, (duration - t.audio_fade_in).min(MAX_DURATION));
    }
    if project
        .clips
        .iter()
        .any(|c| c.transitions != Transitions::default())
    {
        project.version = project.version.max(3);
    }
    // Sound fades are format 4: older versions would silently drop them.
    if project
        .clips
        .iter()
        .any(|c| c.transitions.audio_fade_in > 0 || c.transitions.audio_fade_out > 0)
    {
        project.version = project.version.max(4);
    }
}

pub fn apply(project: &mut Project, ids: &HashSet<u64>, kind: Kind, duration: Tick) -> bool {
    let before: Vec<_> = project.clips.iter().map(|c| c.transitions).collect();
    for i in 0..project.clips.len() {
        if !ids.contains(&project.clips[i].id) {
            continue;
        }
        let duration = duration.clamp(0, MAX_DURATION);
        match kind {
            Kind::FadeIn => {
                if duration > 0 && i > 0 {
                    project.clips[i - 1].transitions.crossfade = 0;
                }
                let clip = &mut project.clips[i];
                clip.transitions.fade_in = duration;
                clip.transitions.fade_out = clip
                    .transitions
                    .fade_out
                    .min((clip.duration - duration).max(0));
            }
            Kind::FadeOut => {
                let clip = &mut project.clips[i];
                if duration > 0 {
                    clip.transitions.crossfade = 0;
                }
                clip.transitions.fade_out = duration;
                clip.transitions.fade_in = clip
                    .transitions
                    .fade_in
                    .min((clip.duration - duration).max(0));
            }
            Kind::Crossfade => {
                if i + 1 == project.clips.len() {
                    continue;
                }
                let clip = &mut project.clips[i];
                clip.transitions.crossfade = duration;
                if duration >= 2 {
                    clip.transitions.fade_out = 0;
                    project.clips[i + 1].transitions.fade_in = 0;
                }
            }
            Kind::AudioFadeIn => {
                let clip = &mut project.clips[i];
                let t = &mut clip.transitions;
                t.audio_fade_in = duration;
                t.audio_fade_out = t.audio_fade_out.min((clip.duration - duration).max(0));
            }
            Kind::AudioFadeOut => {
                let clip = &mut project.clips[i];
                let t = &mut clip.transitions;
                t.audio_fade_out = duration;
                t.audio_fade_in = t.audio_fade_in.min((clip.duration - duration).max(0));
            }
        }
    }
    reconcile(project);
    before
        .iter()
        .zip(&project.clips)
        .any(|(a, c)| *a != c.transitions)
}

/// Resets either the picture transitions or the sound fades of the given clips.
pub fn reset(project: &mut Project, ids: &HashSet<u64>, audio: bool) -> bool {
    let before: Vec<_> = project.clips.iter().map(|c| c.transitions).collect();
    for clip in &mut project.clips {
        if ids.contains(&clip.id) {
            let t = &mut clip.transitions;
            if audio {
                t.audio_fade_in = 0;
                t.audio_fade_out = 0;
            } else {
                *t = Transitions {
                    audio_fade_in: t.audio_fade_in,
                    audio_fade_out: t.audio_fade_out,
                    ..Default::default()
                };
            }
        }
    }
    reconcile(project);
    before
        .iter()
        .zip(&project.clips)
        .any(|(a, c)| *a != c.transitions)
}

/// Sound gain at a clip-local sample (48 kHz): linear ramps from and to silence.
pub fn audio_gain(t: Transitions, sample: i64, duration: Tick) -> f64 {
    let per_tick = 1600.0;
    let mut gain: f64 = 1.0;
    if t.audio_fade_in > 0 {
        gain = gain.min(sample as f64 / (t.audio_fade_in as f64 * per_tick));
    }
    if t.audio_fade_out > 0 {
        gain = gain.min(
            (duration as f64 * per_tick - sample as f64) / (t.audio_fade_out as f64 * per_tick),
        );
    }
    gain.clamp(0.0, 1.0)
}

/// Image fades use endpoint-inclusive ramps: the first/last affected frame is black.
pub fn opacity(t: Transitions, local: Tick, duration: Tick) -> f32 {
    opacity_at(t, local as f64, duration)
}
pub fn opacity_at(t: Transitions, local: f64, duration: Tick) -> f32 {
    if t.fade_in > 0 && local < t.fade_in as f64 {
        return (local.max(0.0) / (t.fade_in - 1).max(1) as f64) as f32;
    }
    if t.fade_out > 0 && local >= (duration - t.fade_out) as f64 {
        return (((duration - 1) as f64 - local).max(0.0) / (t.fade_out - 1).max(1) as f64) as f32;
    }
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{History, Media},
        render::Plan,
    };

    fn project() -> Project {
        let mut p = Project::default();
        let id = p.alloc_id();
        p.media.push(Media {
            id,
            original: "source.mov".into(),
            proxy: "proxy.mp4".into(),
            name: "Test".into(),
            duration: 300,
            width: 320,
            height: 180,
            has_audio: true,
            source_rate: None,
            thumbnail: Default::default(),
            hdr: None,
            audio_track: None,
        });
        for _ in 0..3 {
            p.append(id);
        }
        p
    }
    fn set(p: &mut Project, index: usize, kind: Kind, duration: Tick) {
        apply(p, &HashSet::from([p.clips[index].id]), kind, duration);
    }

    #[test]
    fn conflicts_resolve_at_the_join_and_bulk_edits_undo_together() {
        let mut p = project();
        set(&mut p, 0, Kind::FadeOut, 30);
        set(&mut p, 1, Kind::FadeIn, 45);
        let before = p.clone();
        let ids = p.clips.iter().map(|c| c.id).collect();
        assert!(apply(&mut p, &ids, Kind::Crossfade, 60));
        assert_eq!(
            p.clips
                .iter()
                .map(|c| c.transitions.crossfade)
                .collect::<Vec<_>>(),
            vec![60, 60, 0]
        );
        assert_eq!(p.clips[0].transitions.fade_out, 0);
        assert_eq!(p.clips[1].transitions.fade_in, 0);
        assert_eq!(p.duration(), 900);
        let mut history = History::default();
        history.record(before.clone(), &p);
        assert!(history.undo(&mut p));
        assert_eq!(p, before);
        assert!(history.redo(&mut p));
        set(&mut p, 1, Kind::FadeIn, 12);
        assert_eq!(p.clips[0].transitions.crossfade, 0);
        assert_eq!(p.clips[1].transitions.crossfade, 60);
        set(&mut p, 1, Kind::FadeOut, 15);
        assert_eq!(p.clips[1].transitions.crossfade, 0);
        assert_eq!(p.clips[1].transitions.fade_in, 12);
    }

    #[test]
    fn short_clips_and_chained_transitions_cover_every_frame_once() {
        for length in 1..=31 {
            let mut p = project();
            for c in &mut p.clips {
                c.duration = length;
                c.transitions = Transitions {
                    fade_in: 150,
                    fade_out: 150,
                    crossfade: 150,
                    ..Default::default()
                };
            }
            reconcile(&mut p);
            let mut cursor = 0;
            while cursor < p.duration() {
                let plan = Plan::at(&p, cursor).unwrap();
                assert!(plan.end > cursor && plan.end <= p.duration());
                for frame in cursor..plan.end {
                    let seek = Plan::at(&p, frame).unwrap();
                    assert_eq!(seek.end, plan.end);
                    assert_eq!(seek.inputs.len(), plan.inputs.len());
                }
                cursor = plan.end;
            }
            for (i, c) in p.clips.iter().enumerate() {
                let incoming = if i == 0 {
                    0
                } else {
                    p.clips[i - 1].transitions.crossfade
                };
                assert!(
                    c.transitions.fade_in + c.transitions.fade_out + incoming - incoming / 2
                        + c.transitions.crossfade / 2
                        <= length
                );
            }
        }
    }

    #[test]
    fn edits_keep_only_existing_joins_and_clamp_transition_lengths() {
        let mut p = project();
        set(&mut p, 0, Kind::FadeIn, 30);
        set(&mut p, 0, Kind::Crossfade, 60);
        assert!(p.split(150));
        assert_eq!(
            p.clips[0].transitions,
            Transitions {
                fade_in: 30,
                ..Default::default()
            }
        );
        assert_eq!(
            p.clips[1].transitions,
            Transitions {
                crossfade: 60,
                ..Default::default()
            }
        );
        let id = p.clips[1].id;
        p.trim_edge(id, false, -140);
        assert_eq!(p.clips[1].transitions.crossfade, 10);
        // Removing the crossfade's destination must not silently retarget it.
        p.delete_range(160, 460);
        assert_eq!(p.clips[1].transitions.crossfade, 0);
        set(&mut p, 0, Kind::Crossfade, 10);
        p.delete_clip(p.clips[1].id);
        assert_eq!(p.clips[0].transitions.crossfade, 0);
    }

    #[test]
    fn fades_have_black_endpoints_and_projects_round_trip() {
        let t = Transitions {
            fade_in: 4,
            fade_out: 4,
            crossfade: 0,
            ..Default::default()
        };
        assert_eq!(opacity(t, 0, 10), 0.0);
        assert_eq!(opacity(t, 9, 10), 0.0);
        assert_eq!(opacity(t, 3, 10), 1.0);
        assert_eq!(opacity(t, 6, 10), 1.0);
        assert!((opacity(t, 1, 10) - 1.0 / 3.0).abs() < 1e-6);
        let mut p = project();
        set(&mut p, 0, Kind::FadeIn, 30);
        assert_eq!(p.version, 3);
        let mut loaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        loaded.validate().unwrap();
        assert_eq!(loaded, p);
        let mut old = serde_json::to_value(project()).unwrap();
        for clip in old["clips"].as_array_mut().unwrap() {
            clip.as_object_mut().unwrap().remove("transitions");
        }
        let mut loaded: Project = serde_json::from_value(old).unwrap();
        loaded.validate().unwrap();
        assert!(loaded
            .clips
            .iter()
            .all(|c| c.transitions == Transitions::default()));
    }

    #[test]
    fn sound_fades_are_independent_clamped_and_reset_separately() {
        let mut p = project();
        let ids: HashSet<u64> = p.clips.iter().map(|c| c.id).collect();
        set(&mut p, 0, Kind::AudioFadeIn, 200);
        set(&mut p, 0, Kind::AudioFadeOut, 60);
        set(&mut p, 0, Kind::FadeIn, 30);
        set(&mut p, 0, Kind::Crossfade, 60);
        let t = p.clips[0].transitions;
        assert_eq!((t.audio_fade_in, t.audio_fade_out), (MAX_DURATION, 60));
        assert_eq!((t.fade_in, t.crossfade), (30, 60));
        p.clips[0].duration = 100;
        reconcile(&mut p);
        let t = p.clips[0].transitions;
        assert!(t.audio_fade_in + t.audio_fade_out <= 100);
        assert!(reset(&mut p, &ids, false));
        let t = p.clips[0].transitions;
        assert_eq!((t.fade_in, t.crossfade, t.audio_fade_in > 0), (0, 0, true));
        assert!(reset(&mut p, &ids, true));
        assert_eq!(p.clips[0].transitions, Transitions::default());
        // A split never leaves a fade at the new cut.
        set(&mut p, 1, Kind::AudioFadeIn, 30);
        set(&mut p, 1, Kind::AudioFadeOut, 30);
        assert!(p.split(p.clips[0].duration + 150));
        assert_eq!(p.clips[1].transitions.audio_fade_out, 0);
        assert_eq!(p.clips[2].transitions.audio_fade_in, 0);
        assert_eq!(p.clips[1].transitions.audio_fade_in, 30);
        assert_eq!(p.clips[2].transitions.audio_fade_out, 30);
        assert_eq!(p.version, 4);
        let t = Transitions {
            audio_fade_in: 30,
            audio_fade_out: 30,
            ..Default::default()
        };
        assert_eq!(audio_gain(t, 0, 90), 0.0);
        assert_eq!(audio_gain(t, 24000, 90), 0.5);
        assert_eq!(audio_gain(t, 60 * 1600, 90), 1.0);
        assert_eq!(audio_gain(t, 90 * 1600, 90), 0.0);
    }
}

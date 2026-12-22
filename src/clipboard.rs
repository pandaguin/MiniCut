//! Copy and paste on the timeline: main-track clips, or items on the top, music and text
//! tracks. Copies keep every setting; pasted ones get new ids.
use crate::{
    model::{Clip, Project, Tick},
    tracks::Item,
};
use std::collections::HashSet;

/// What was copied.
#[derive(Clone, Debug, PartialEq)]
pub enum Clipboard {
    /// Main-track clips, in timeline order.
    Clips(Vec<Clip>),
    /// Optional-track items, by start.
    Items(Vec<Item>),
}

impl Clipboard {
    /// The selected main-track clips, in timeline order.
    pub fn clips(project: &Project, ids: &HashSet<u64>) -> Option<Self> {
        let clips: Vec<Clip> = project
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .cloned()
            .collect();
        (!clips.is_empty()).then_some(Self::Clips(clips))
    }
    /// Optional-track items, by start.
    pub fn items(project: &Project, ids: &[u64]) -> Option<Self> {
        let mut items: Vec<Item> = project
            .tracks
            .items
            .iter()
            .filter(|i| ids.contains(&i.id))
            .cloned()
            .collect();
        items.sort_by_key(|i| i.start);
        (!items.is_empty()).then_some(Self::Items(items))
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Clips(c) => c.len(),
            Self::Items(i) => i.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Short description, also put on the system clipboard.
    pub fn describe(&self) -> String {
        let n = self.len();
        let what = match self {
            Self::Clips(_) => "clip",
            Self::Items(_) => "item",
        };
        format!("MiniCut: {n} {what}{}", if n == 1 { "" } else { "s" })
    }
    /// Pastes at `at` and returns the new ids. Clips go into the main track at the playhead,
    /// splitting the clip under it; items keep their spacing and take the first free room
    /// on their own track at or after their spot.
    pub fn paste(&self, project: &mut Project, at: Tick) -> Vec<u64> {
        match self {
            Self::Clips(clips) => paste_clips(project, clips, at),
            Self::Items(items) => paste_items(project, items, at),
        }
    }
}

fn paste_clips(project: &mut Project, clips: &[Clip], at: Tick) -> Vec<u64> {
    let at = at.clamp(0, project.duration());
    project.split(at);
    // The cut at `at`: after the clips that end there.
    let mut index = 0;
    let mut start = 0;
    while index < project.clips.len() && start < at {
        start += project.clips[index].duration;
        index += 1;
    }
    let mut ids = Vec::new();
    // What follows on the other tracks moves along with the clips after the paste.
    let length: Tick = clips
        .iter()
        .filter(|c| project.media(c.media_id).is_some())
        .map(|c| c.duration)
        .sum();
    project.tracks.shift_from(start, length);
    for clip in clips {
        // Its source may have been removed from the library since.
        if project.media(clip.media_id).is_none() {
            continue;
        }
        let mut copy = clip.clone();
        copy.id = project.alloc_id();
        ids.push(copy.id);
        if copy.still {
            project.version = project.version.max(9);
        }
        if copy.effects.speed != 1.0 {
            project.version = project.version.max(15);
        }
        project.clips.insert(index, copy);
        index += 1;
    }
    crate::transitions::reconcile(project);
    ids
}

fn paste_items(project: &mut Project, items: &[Item], at: Tick) -> Vec<u64> {
    let total = project.duration();
    let Some(first) = items.iter().map(|i| i.start).min() else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for item in items {
        if item.media.is_some_and(|m| project.media(m).is_none()) {
            continue;
        }
        let mut start = (at + item.start - first).max(0);
        // Past anything already there, as when dropping from the library.
        while let Some(end) = project
            .tracks
            .items
            .iter()
            .find(|i| i.kind == item.kind && i.start <= start && start < i.end())
            .map(|i| i.end())
        {
            start = end;
        }
        if start >= total {
            continue;
        }
        let next = project
            .tracks
            .items
            .iter()
            .filter(|i| i.kind == item.kind && i.start > start)
            .map(|i| i.start)
            .min()
            .unwrap_or(total)
            .min(total);
        let mut copy = item.clone();
        copy.id = project.alloc_id();
        copy.start = start;
        copy.duration = item.duration.min(next - start).max(1);
        // A shortened title keeps fades that fit.
        copy.fit_fades();
        if project.tracks.validate_item(project, &copy).is_ok() {
            ids.push(copy.id);
            project.tracks.items.push(copy);
        }
    }
    if !ids.is_empty() {
        project.version = project.version.max(11);
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Media,
        tracks::{Item, Kind},
    };
    use std::path::PathBuf;

    fn project() -> Project {
        let mut p = Project::default();
        let id = p.alloc_id();
        p.media.push(Media {
            id,
            original: "original.mov".into(),
            proxy: "proxy.mp4".into(),
            thumbnail: PathBuf::new(),
            hdr: None,
            audio_track: None,
            name: "Test".into(),
            duration: 300,
            width: 1280,
            height: 720,
            has_audio: true,
            source_rate: None,
        });
        p.append(id);
        p.split(100);
        p.split(200);
        p
    }

    #[test]
    fn clips_paste_at_the_playhead_splitting_the_clip_there() {
        let mut p = project();
        p.clips[1].effects.brightness = 0.3;
        let ids = HashSet::from([p.clips[1].id, p.clips[2].id]);
        let copied = Clipboard::clips(&p, &ids).unwrap();
        assert_eq!(copied.describe(), "MiniCut: 2 clips");
        // Halfway into the first clip.
        let new = copied.paste(&mut p, 50);
        assert_eq!(new.len(), 2);
        let spans: Vec<_> = p.clips.iter().map(|c| (c.source_in, c.duration)).collect();
        assert_eq!(
            spans,
            [
                (0, 50),
                (100, 100),
                (200, 100),
                (50, 50),
                (100, 100),
                (200, 100)
            ]
        );
        assert_eq!(p.clips[1].id, new[0]);
        assert_eq!(p.clips[1].effects.brightness, 0.3);
        assert!(p.validate().is_ok());
        // At a cut, nothing is split; at the end, they go last.
        let end = p.duration();
        copied.paste(&mut p, end);
        assert_eq!(p.clips.len(), 8);
        assert_eq!(p.clips[6].source_in, 100);
    }

    #[test]
    fn items_keep_their_spacing_and_find_free_room() {
        let mut p = project();
        let media = p.media[0].id;
        for (start, kind) in [(0, Kind::Broll), (40, Kind::Text)] {
            let id = p.alloc_id();
            p.tracks.items.push(Item {
                id,
                kind,
                start,
                duration: 30,
                source_in: 0,
                media: (kind == Kind::Broll).then_some(media),
                text: "Hi".into(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        let ids: Vec<u64> = p.tracks.items.iter().map(|i| i.id).collect();
        let copied = Clipboard::items(&p, &ids).unwrap();
        // At 10 the top track is taken until 30, so the picture moves there; the title
        // keeps its 40-tick offset (50) but the text track is taken until 70.
        let new = copied.paste(&mut p, 10);
        assert_eq!(new.len(), 2);
        let pasted: Vec<_> = p
            .tracks
            .items
            .iter()
            .filter(|i| new.contains(&i.id))
            .map(|i| (i.kind, i.start, i.duration))
            .collect();
        assert_eq!(pasted, [(Kind::Broll, 30, 30), (Kind::Text, 70, 30)]);
        // Near the end, items are shortened to fit.
        let new = copied.paste(&mut p, 285);
        let last = p.tracks.items.iter().find(|i| i.id == new[0]).unwrap();
        assert_eq!((last.start, last.duration), (285, 15));
        assert_eq!(new.len(), 1);
        assert!(p.validate().is_ok());
    }
}

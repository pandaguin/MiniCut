//! Field-level edits keep unrelated per-clip adjustments intact during batch editing.
use crate::model::{Effects, Project};
use std::collections::HashSet;

macro_rules! fields {
    ($($name:ident => $($path:ident).+, $audio:literal;)+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
        pub enum Field { $($name,)+ Look, Equalizer, WheelHue(usize), WheelSaturation(usize), WheelRange(usize) }
        impl Field {
            pub fn all() -> Vec<Self> {
                let mut all=vec![$(Self::$name,)+ Self::Look, Self::Equalizer];
                for i in 0..4 {all.extend([Self::WheelHue(i),Self::WheelSaturation(i),Self::WheelRange(i)]);}
                all
            }
            pub fn audio(self)->bool { match self {$(Self::$name=>$audio,)+Self::Equalizer=>true,_=>false} }
            pub fn same(self,a:&Effects,b:&Effects)->bool { match self {
                $(Self::$name=>a.$($path).+ == b.$($path).+,)+
                Self::Look=>a.grading.preset==b.grading.preset && a.grading.lut_id==b.grading.lut_id,
                Self::Equalizer=>a.equalizer==b.equalizer,
                Self::WheelHue(i)=>a.grading.wheels[i].hue==b.grading.wheels[i].hue,
                Self::WheelSaturation(i)=>a.grading.wheels[i].saturation==b.grading.wheels[i].saturation,
                Self::WheelRange(i)=>a.grading.wheels[i].range==b.grading.wheels[i].range,
            }}
            fn copy(self,from:&Effects,to:&mut Effects) {match self {
                $(Self::$name=>to.$($path).+ = from.$($path).+,)+
                Self::Look=>{to.grading.preset=from.grading.preset;to.grading.lut_id=from.grading.lut_id.clone();to.grading.lut=from.grading.lut.clone();},
                Self::Equalizer=>to.equalizer=from.equalizer.clone(),
                Self::WheelHue(i)=>to.grading.wheels[i].hue=from.grading.wheels[i].hue,
                Self::WheelSaturation(i)=>to.grading.wheels[i].saturation=from.grading.wheels[i].saturation,
                Self::WheelRange(i)=>to.grading.wheels[i].range=from.grading.wheels[i].range,
            }}
        }
    }
}
fields! {
    Brightness=>brightness,false; Contrast=>contrast,false; Saturation=>saturation,false;
    Vibrance=>vibrance,false; Temperature=>temperature,false; Tint=>tint,false;
    Shadows=>shadows,false; Highlights=>highlights,false;
    Exposure=>exposure,false; Vignette=>vignette,false; Sharpen=>sharpen,false; Denoise=>denoise,false;
    Volume=>volume_db,true; Noise=>noise_reduction,true;
    Compressor=>compressor,true; Profile=>compressor_profile,true; Compression=>compressor_amount,true;
    EqOn=>eq_on,true; Normalize=>normalize,true; Target=>loudness_target,true;
    Limiter=>limiter,true; LimiterGain=>limiter_gain_db,true; Ceiling=>ceiling_db,true;
    LookMix=>grading.mix,false;
    Scale=>transform.scale,false; Rotation=>transform.rotation,false;
    PositionX=>transform.x,false; PositionY=>transform.y,false;
    Crop=>transform.crop,false; CropAspect=>transform.aspect,false;
    FlipH=>transform.flip_h,false; FlipV=>transform.flip_v,false;
    Stabilize=>stabilize,false; Speed=>speed,false;
}

pub fn apply(
    project: &mut Project,
    ids: &HashSet<u64>,
    values: &Effects,
    fields: &HashSet<Field>,
) -> bool {
    let audio_media: HashSet<_> = project
        .media
        .iter()
        .filter(|m| m.has_audio)
        .map(|m| m.id)
        .collect();
    let mut changed = false;
    // Speed changes a clip's length, so it goes through the project.
    if fields.contains(&Field::Speed) {
        let main: Vec<u64> = project
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .map(|c| c.id)
            .collect();
        for id in main {
            changed |= project.set_speed(id, values.speed);
        }
    }
    for clip in &mut project.clips {
        if !ids.contains(&clip.id) {
            continue;
        }
        for field in fields {
            if *field == Field::Speed || field.audio() && !audio_media.contains(&clip.media_id) {
                continue;
            }
            if !field.same(&clip.effects, values) {
                field.copy(values, &mut clip.effects);
                changed = true;
            }
        }
    }
    // Items on the optional tracks take the same settings (titles have none).
    for item in &mut project.tracks.items {
        if !ids.contains(&item.id) || item.kind == crate::tracks::Kind::Text {
            continue;
        }
        let sound = item.media.is_some_and(|m| audio_media.contains(&m));
        for field in fields {
            // Speed is for the main track only.
            if *field == Field::Speed || field.audio() && !sound {
                continue;
            }
            if !field.same(&item.effects, values) {
                field.copy(values, &mut item.effects);
                changed = true;
            }
        }
    }
    // Settings on optional-track items are format 12.
    if project
        .tracks
        .items
        .iter()
        .any(|i| i.effects != Effects::default())
    {
        project.version = project.version.max(12);
    }
    if project
        .clips
        .iter()
        .any(|c| c.effects.grading.preset >= 5 || c.effects.grading.lut_id.is_some())
    {
        project.version = project.version.max(2);
    }
    // Transforms are format 5: older versions would silently drop them.
    if project
        .clips
        .iter()
        .any(|c| !c.effects.transform.is_identity())
    {
        project.version = project.version.max(5);
    }
    // Stabilization is format 6.
    if project
        .clips
        .iter()
        .any(|c| c.effects.stabilize != crate::stabilize::Level::Off)
    {
        project.version = project.version.max(6);
    }
    // Exposure, vignette, sharpen and noise reduction (0.16) are format 10.
    if project.clips.iter().any(|c| {
        let e = &c.effects;
        e.exposure != 0.0 || e.vignette != 0.0 || e.sharpen != 0.0 || e.denoise != 0.0
    }) {
        project.version = project.version.max(10);
    }
    // Flips and still frames (0.15) are format 9.
    if project
        .clips
        .iter()
        .any(|c| c.effects.transform.flip_h || c.effects.transform.flip_v || c.still)
    {
        project.version = project.version.max(9);
    }
    // The point equalizer of 0.14 is format 8.
    if project
        .clips
        .iter()
        .any(|c| !c.effects.equalizer.is_flat() || !c.effects.eq_on)
    {
        project.version = project.version.max(8);
    }
    // The compressor, limiter gain and loudness normalize of 0.12 are format 7.
    if project.clips.iter().any(|c| {
        let e = &c.effects;
        e.compressor || e.normalize || e.limiter_gain_db != 0.0
    }) {
        project.version = project.version.max(7);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        grading::Wheel,
        model::{History, Media},
    };
    use std::path::PathBuf;
    fn project() -> Project {
        let mut p = Project::default();
        p.media.push(Media {
            id: 1,
            original: "original.mov".into(),
            proxy: "proxy.mp4".into(),
            name: "Test".into(),
            duration: 300,
            width: 1280,
            height: 720,
            has_audio: true,
            source_rate: None,
            thumbnail: PathBuf::new(),
            hdr: None,
            audio_track: None,
        });
        p.next_id = 2;
        for _ in 0..3 {
            p.append(1);
        }
        p.clips[0].effects.volume_db = -6.0;
        p.clips[1].effects.volume_db = -12.0;
        p.clips[0].effects.contrast = 0.8;
        p.clips[1].effects.contrast = 1.3;
        p
    }
    #[test]
    fn every_control_updates_only_selected_fields_and_clips() {
        let base = project();
        let ids = [base.clips[0].id, base.clips[1].id].into_iter().collect();
        let mut values = Effects {
            brightness: 0.2,
            contrast: 1.2,
            saturation: 1.7,
            vibrance: 0.4,
            temperature: 0.4,
            tint: 0.3,
            shadows: -0.3,
            highlights: 0.6,
            exposure: 0.5,
            vignette: 0.4,
            sharpen: 0.3,
            denoise: 0.2,
            volume_db: -3.0,
            noise_reduction: 0.4,
            compressor: true,
            compressor_profile: crate::dynamics::Profile::Podcast,
            compressor_amount: 0.8,
            eq_on: false,
            normalize: true,
            loudness_target: crate::dynamics::Target::Broadcast,
            limiter: false,
            limiter_gain_db: 4.0,
            ceiling_db: -5.0,
            equalizer: (crate::equalizer::PRESETS[1].build)(),
            ..Default::default()
        };
        values.grading.preset = 2;
        values.grading.mix = 0.4;
        values.transform = crate::transform::Transform {
            scale: 1.5,
            rotation: 10.0,
            x: 0.1,
            y: -0.1,
            crop: [0.1, 0.0, 0.0, 0.2],
            aspect: crate::transform::Aspect::Square,
            flip_h: true,
            flip_v: true,
        };
        values.stabilize = crate::stabilize::Level::Standard;
        values.speed = 2.0;
        values.grading.wheels = [Wheel {
            hue: 230.0,
            saturation: 0.4,
            range: 0.8,
        }; 4];
        for field in Field::all() {
            let mut p = base.clone();
            assert!(apply(&mut p, &ids, &values, &[field].into_iter().collect()));
            for i in 0..2 {
                for other in Field::all() {
                    assert!(
                        other.same(
                            &p.clips[i].effects,
                            if other == field {
                                &values
                            } else {
                                &base.clips[i].effects
                            }
                        ),
                        "{field:?} changed {other:?}"
                    );
                }
            }
            assert_eq!(p.clips[2], base.clips[2]);
        }
    }
    #[test]
    fn panel_reset_applies_even_when_reference_clip_is_already_default() {
        let mut p = project();
        p.clips[0].effects = Effects::default();
        p.clips[1].effects.grading.preset = 3;
        let before = p.clone();
        let ids = p.clips[..2].iter().map(|c| c.id).collect();
        let fields = Field::all().into_iter().filter(|f| !f.audio()).collect();
        assert!(apply(&mut p, &ids, &Effects::default(), &fields));
        assert_eq!(p.clips[1].effects.contrast, 1.0);
        assert_eq!(p.clips[1].effects.grading.preset, 0);
        assert_eq!(p.clips[1].effects.volume_db, -12.0);
        assert_eq!(p.clips[2], before.clips[2]);
        let mut h = History::default();
        h.record(before.clone(), &p);
        h.undo(&mut p);
        assert_eq!(p, before);
    }
    #[test]
    fn old_compression_becomes_the_voice_compressor_and_is_not_written_back() {
        let mut e: Effects = serde_json::from_str(r#"{"compression":0.6,"limiter":true}"#).unwrap();
        e.sanitize();
        assert!(e.compressor);
        assert_eq!(e.compressor_amount, 0.6);
        assert_eq!(e.compressor_profile, crate::dynamics::Profile::Voice);
        assert!(!serde_json::to_string(&e)
            .unwrap()
            .contains("\"compression\""));
        let mut off: Effects = serde_json::from_str(r#"{"compression":0.0}"#).unwrap();
        off.sanitize();
        assert!(!off.compressor && off.compressor_amount == 0.5);
    }
    #[test]
    fn edits_reach_selected_optional_track_items_but_not_titles() {
        let mut p = project();
        for (id, kind) in [
            (50, crate::tracks::Kind::Broll),
            (51, crate::tracks::Kind::Text),
        ] {
            p.tracks.items.push(crate::tracks::Item {
                id,
                kind,
                start: 0,
                duration: 30,
                source_in: 0,
                media: (kind == crate::tracks::Kind::Broll).then_some(p.media[0].id),
                text: String::new(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        let values = Effects {
            brightness: 0.3,
            ..Default::default()
        };
        let ids = [50, 51].into_iter().collect();
        assert!(apply(
            &mut p,
            &ids,
            &values,
            &[Field::Brightness].into_iter().collect()
        ));
        assert_eq!(p.tracks.items[0].effects.brightness, 0.3);
        assert_eq!(p.tracks.items[1].effects.brightness, 0.0);
        assert!(p.clips.iter().all(|c| c.effects.brightness == 0.0));
        assert!(p.version >= 12);
    }
    #[test]
    fn audio_edits_skip_silent_media() {
        let mut p = project();
        p.media[0].has_audio = false;
        let before = p.clone();
        let ids = p.clips.iter().map(|c| c.id).collect();
        let fields = [Field::Volume].into_iter().collect();
        assert!(!apply(&mut p, &ids, &Effects::default(), &fields));
        assert_eq!(p, before);
    }
}

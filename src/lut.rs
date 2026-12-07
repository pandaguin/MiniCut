//! Validated 3D CUBE assets. Tables are shared between clips and undo snapshots.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::{Arc, OnceLock},
};

#[derive(Debug, Serialize, Deserialize)]
struct Table {
    name: String,
    size: usize,
    min: [f32; 3],
    max: [f32; 3],
    values: Vec<[f32; 3]>,
}

#[derive(Debug, Serialize)]
pub struct Cube {
    #[serde(flatten)]
    table: Table,
    #[serde(skip)]
    id: String,
}
impl PartialEq for Cube {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<'de> Deserialize<'de> for Cube {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_table(Table::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
impl Cube {
    fn from_table(mut table: Table) -> Result<Self, String> {
        if !(2..=65).contains(&table.size) || table.values.len() != table.size.pow(3) {
            return Err(
                "Use a 3D .cube LUT with 2–65 points per axis and a complete table.".into(),
            );
        }
        if (0..3).any(|i| {
            !table.min[i].is_finite() || !table.max[i].is_finite() || table.max[i] <= table.min[i]
        }) || table
            .values
            .iter()
            .flatten()
            .any(|v| !v.is_finite() || v.abs() > 65504.0)
        {
            return Err("The LUT contains invalid numbers or input bounds.".into());
        }
        table.name = table
            .name
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        if table.name.trim().is_empty() {
            table.name = "Imported LUT".into();
        }
        let mut hash = Sha256::new();
        hash.update((table.size as u32).to_le_bytes());
        for v in table
            .min
            .iter()
            .chain(&table.max)
            .chain(table.values.iter().flatten())
        {
            hash.update(v.to_le_bytes());
        }
        // Name is metadata, so importing an identical table under another filename deduplicates.
        Ok(Self {
            table,
            id: format!("{:x}", hash.finalize()),
        })
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn name(&self) -> &str {
        &self.table.name
    }
    pub fn size(&self) -> usize {
        self.table.size
    }
    pub fn nodes(&self) -> usize {
        self.table.values.len()
    }
    pub fn read(path: &Path) -> Result<Arc<Self>, String> {
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|e| e.to_string())?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("LUT files must be smaller than 16 MB.".into());
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| "This LUT is not a text .cube file.")?;
        Self::parse(
            text,
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported LUT"),
        )
        .map(Arc::new)
    }
    pub fn parse(text: &str, fallback: &str) -> Result<Self, String> {
        let mut table = Table {
            name: fallback.into(),
            size: 0,
            min: [0.0; 3],
            max: [1.0; 3],
            values: Vec::new(),
        };
        let mut domain_seen = [false; 2];
        for (line_number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<_> = line.split_whitespace().collect();
            let invalid = || format!("Invalid CUBE data on line {}.", line_number + 1);
            let triple = |parts: &[&str]| -> Result<[f32; 3], String> {
                if parts.len() != 3 {
                    return Err(invalid());
                }
                Ok([
                    parts[0].parse().map_err(|_| invalid())?,
                    parts[1].parse().map_err(|_| invalid())?,
                    parts[2].parse().map_err(|_| invalid())?,
                ])
            };
            match parts[0] {
                "TITLE" => {table.name=line[5..].trim().trim_matches('"').into();},
                "LUT_3D_SIZE" => {
                    if parts.len()!=2 || table.size!=0 || !table.values.is_empty() {return Err(invalid());}
                    table.size=parts[1].parse().map_err(|_|invalid())?;
                    if !(2..=65).contains(&table.size) {return Err("Supported 3D LUT sizes are 2–65.".into());}
                },
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let index=usize::from(parts[0]=="DOMAIN_MAX");
                    if domain_seen[index] || !table.values.is_empty() {return Err(invalid());}
                    domain_seen[index]=true;
                    if index==0 {table.min=triple(&parts[1..])?;} else {table.max=triple(&parts[1..])?;}
                },
                "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" => return Err("1D and combined shaper LUTs are not supported. Choose a standalone 3D .cube LUT.".into()),
                "LUT_3D_INPUT_RANGE" => {
                    if parts.len()!=3 || domain_seen.iter().any(|x|*x) || !table.values.is_empty() {return Err(invalid());}
                    table.min=[parts[1].parse().map_err(|_|invalid())?;3];
                    table.max=[parts[2].parse().map_err(|_|invalid())?;3];
                    domain_seen=[true;2];
                },
                _ => {
                    if table.size==0 || table.values.len()>=table.size.pow(3) {return Err(invalid());}
                    table.values.push(triple(&parts)?);
                }
            }
        }
        Self::from_table(table)
    }
    /// Red varies fastest in the CUBE table. Six tetrahedra cover each lattice cell.
    pub fn sample(&self, input: [f32; 3]) -> [f32; 3] {
        let n = self.table.size;
        let p: [f32; 3] = std::array::from_fn(|i| {
            ((input[i] - self.table.min[i]) / (self.table.max[i] - self.table.min[i]))
                .clamp(0.0, 1.0)
                * (n - 1) as f32
        });
        let base = p.map(|v| (v.floor() as usize).min(n - 2));
        let f: [f32; 3] = std::array::from_fn(|i| p[i] - base[i] as f32);
        let mut axes = [0, 1, 2];
        axes.sort_by(|a, b| f[*b].total_cmp(&f[*a]));
        let at = |v: [usize; 3]| self.table.values[(v[2] * n + v[1]) * n + v[0]];
        let mut one = base;
        one[axes[0]] += 1;
        let mut two = one;
        two[axes[1]] += 1;
        let corners = [at(base), at(one), at(two), at(base.map(|v| v + 1))];
        let weights = [
            1.0 - f[axes[0]],
            f[axes[0]] - f[axes[1]],
            f[axes[1]] - f[axes[2]],
            f[axes[2]],
        ];
        std::array::from_fn(|i| (0..4).map(|j| corners[j][i] * weights[j]).sum())
    }
}

pub fn bundled() -> &'static [Arc<Cube>] {
    static TABLES: OnceLock<Vec<Arc<Cube>>> = OnceLock::new();
    TABLES.get_or_init(|| {
        [
            include_str!("../resources/luts/daedal/DAEDAL_01_Stock_250D.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_02_Stock_500T.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_03_Portrait_400.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_04_Reversal_100.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_05_Expired.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_06_Home_Movie.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_07_Mono_Silver.cube"),
            include_str!("../resources/luts/daedal/DAEDAL_08_Mono_Contrast.cube"),
        ]
        .iter()
        .map(|text| Arc::new(Cube::parse(text, "DAEDAL").expect("Validated bundled LUT")))
        .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const IDENTITY: &str="TITLE \"Identity\"\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
    #[test]
    fn cube_interpolation_domains_and_invalid_tables() {
        let identity = Cube::parse(IDENTITY, "test").unwrap();
        for input in [
            [0.1, 0.4, 0.8],
            [0.8, 0.4, 0.1],
            [0.4, 0.8, 0.1],
            [0.1, 0.8, 0.4],
            [0.4, 0.1, 0.8],
            [0.8, 0.1, 0.4],
            [0.0; 3],
            [1.0; 3],
        ] {
            let sample = identity.sample(input);
            for i in 0..3 {
                assert!((sample[i] - input[i]).abs() < 1e-6);
            }
        }
        let domain = Cube::parse(
            &IDENTITY.replace(
                "LUT_3D_SIZE 2",
                "LUT_3D_SIZE 2\nDOMAIN_MIN -1 -1 -1\nDOMAIN_MAX 1 1 1",
            ),
            "test",
        )
        .unwrap();
        assert_eq!(domain.sample([0.0; 3]), [0.5; 3]);
        assert_eq!(domain.sample([-2.0, 0.0, 2.0]), [0.0, 0.5, 1.0]);
        for broken in [
            IDENTITY.replace("LUT_3D_SIZE 2", "LUT_3D_SIZE 66"),
            IDENTITY.replace("LUT_3D_SIZE 2", "LUT_1D_SIZE 2"),
            IDENTITY.replace("1 1 1\n", ""),
            IDENTITY.replace("1 1 1", "NaN 1 1"),
            IDENTITY.replace("LUT_3D_SIZE 2", "LUT_3D_SIZE 2\nDOMAIN_MAX 0 0 0"),
            format!("{IDENTITY}1 1 1\n"),
        ] {
            assert!(Cube::parse(&broken, "broken").is_err());
        }
        let bad_json = serde_json::to_string(&identity)
            .unwrap()
            .replace("\"size\":2", "\"size\":65");
        assert!(serde_json::from_str::<Cube>(&bad_json).is_err());
    }
    #[test]
    fn bundled_tables_and_strength_are_valid() {
        assert_eq!(bundled().len(), 8);
        for (i, lut) in bundled().iter().enumerate() {
            assert_eq!(lut.size(), 33);
            let mut grade = crate::grading::Grading {
                preset: 5 + i as u8,
                ..Default::default()
            };
            let input = [0.3, 0.55, 0.8];
            let expected = lut.sample(input).map(|v| v.clamp(0.0, 1.0));
            assert_eq!(grade.transform(input), expected);
            grade.mix = 0.5;
            let half = grade.transform(input);
            for c in 0..3 {
                assert!((half[c] - (input[c] + expected[c]) * 0.5).abs() < 1e-6);
            }
            grade.mix = 0.0;
            assert_eq!(grade.transform(input), input);
            grade.sanitize();
            assert_eq!(grade.preset, 5 + i as u8);
        }
    }
    #[test]
    fn imported_assets_are_embedded_once_shared_and_undoable() {
        use crate::{
            adjustments::{self, Field},
            model::{Effects, History, Media, Project},
        };
        let lut = Arc::new(Cube::parse(IDENTITY, "test").unwrap());
        let mut project = Project::default();
        project.media.push(Media {
            id: 1,
            original: "original.mov".into(),
            proxy: "proxy.mp4".into(),
            name: "Test".into(),
            duration: 90,
            width: 1280,
            height: 720,
            has_audio: true,
            source_rate: None,
            thumbnail: Default::default(),
            hdr: None,
            audio_track: None,
        });
        project.next_id = 2;
        for _ in 0..3 {
            project.append(1);
        }
        let before = project.clone();
        project.add_look(lut.clone()).unwrap();
        project.add_look(lut.clone()).unwrap();
        let ids = project.clips[..2].iter().map(|c| c.id).collect();
        let mut values = Effects::default();
        values.grading.lut_id = Some(lut.id().into());
        values.grading.lut = Some(lut.clone());
        assert!(adjustments::apply(
            &mut project,
            &ids,
            &values,
            &[Field::Look].into_iter().collect()
        ));
        assert_eq!(project.looks.len(), 1);
        assert_eq!(project.clips[2], before.clips[2]);
        let json = serde_json::to_string(&project).unwrap();
        assert_eq!(json.matches("\"values\"").count(), 1);
        let mut restored: Project = serde_json::from_str(&json).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored, project);
        assert!(Arc::ptr_eq(
            restored.clips[0].effects.grading.lut.as_ref().unwrap(),
            restored.clips[1].effects.grading.lut.as_ref().unwrap()
        ));
        let mut history = History::default();
        history.record(before.clone(), &project);
        assert!(history.undo(&mut project));
        assert_eq!(project, before);
        restored.looks.clear();
        assert!(restored.validate().is_err());
    }
}

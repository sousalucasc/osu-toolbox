//! Changes the times and positions in an `.osu` file, one line at a time.

use super::beatmap_file::Changes;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirror {
    Off,
    /// Top and bottom switch places.
    Vertical,
    /// Left and right switch places.
    Horizontal,
    Both,
}

impl Mirror {
    pub const ALL: [Self; 4] = [Self::Off, Self::Vertical, Self::Horizontal, Self::Both];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Vertical => "Vertical",
            Self::Horizontal => "Horizontal",
            Self::Both => "Both",
        }
    }

    /// What goes in the name of the difficulty.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Off => "",
            Self::Vertical => "mirror V",
            Self::Horizontal => "mirror H",
            Self::Both => "mirror HV",
        }
    }

    fn x(self, x: &str) -> Option<String> {
        let on = matches!(self, Self::Horizontal | Self::Both);
        flip(x, 512.0, on)
    }

    fn y(self, y: &str) -> Option<String> {
        let on = matches!(self, Self::Vertical | Self::Both);
        flip(y, 384.0, on)
    }

    /// A slider's path, e.g. `B|100:200|150:250`.
    fn path(self, path: &str) -> String {
        let point = |point: &str| {
            let (x, y) = point.split_once(':')?;
            Some(format!("{}:{}", self.x(x)?, self.y(y)?))
        };
        path.split('|')
            .map(|part| point(part).unwrap_or_else(|| part.to_owned()))
            .collect::<Vec<_>>()
            .join("|")
    }
}

fn flip(value: &str, size: f64, on: bool) -> Option<String> {
    let number: f64 = value.trim().parse().ok()?;
    Some(if on {
        (size - number).to_string()
    } else {
        value.to_owned()
    })
}

pub enum Change {
    Keep,
    Drop,
    To(String),
}

/// What to do with each line of a beatmap.
pub struct Lines {
    /// `None` when the speed is the same.
    rate: Option<f64>,
    mirror: Mirror,
    /// osu! adds this to every time in very old beatmaps.
    offset: f64,
}

impl Lines {
    pub fn new(source: &str, changes: &Changes) -> Self {
        let version = source
            .lines()
            .next()
            .and_then(|line| line.trim_end().rsplit_once(" v"))
            .and_then(|(_, version)| version.parse::<u32>().ok());
        Self {
            rate: changes.moves_time().then(|| changes.file_rate()),
            mirror: changes.mirror,
            offset: if version.is_some_and(|v| v < 5) {
                24.0
            } else {
                0.0
            },
        }
    }

    pub fn change(&self, section: &str, line: &str) -> Change {
        if line.is_empty() || line.starts_with("//") {
            return Change::Keep;
        }
        let new = match (section, self.rate) {
            ("[HitObjects]", _) => self.object(line),
            ("[TimingPoints]", Some(rate)) => self.timing_point(line, rate),
            ("[Events]", Some(rate)) => {
                // osu! can't play a video at another speed.
                if line.starts_with("Video,") || line.starts_with("1,") {
                    return Change::Drop;
                }
                self.event(line, rate)
            }
            ("[General]", Some(_)) => line
                .strip_prefix("PreviewTime:")
                // -1 means there is none.
                .filter(|time| !time.trim().starts_with('-'))
                .and_then(|time| Some(format!("PreviewTime: {}", self.time(time)?))),
            ("[Editor]", Some(_)) => line.strip_prefix("Bookmarks:").map(|times| {
                let times: Vec<_> = times.split(',').filter_map(|t| self.time(t)).collect();
                format!("Bookmarks: {}", times.join(","))
            }),
            _ => None,
        };
        new.map_or(Change::Keep, Change::To)
    }

    /// The new time, rounded because osu! only uses whole milliseconds.
    fn time(&self, time: &str) -> Option<String> {
        let Some(rate) = self.rate else {
            return Some(time.to_owned());
        };
        let time: f64 = time.trim().parse().ok().filter(|t: &f64| t.is_finite())?;
        let new = ((time + self.offset) / rate - self.offset).round();
        // Avoids "-0".
        Some((new + 0.0).to_string())
    }

    fn set_time(&self, fields: &mut [String], ix: usize) {
        if let Some(new) = fields.get(ix).and_then(|time| self.time(time)) {
            fields[ix] = new;
        }
    }

    /// `x,y,time,type,hitSound,...`
    fn object(&self, line: &str) -> Option<String> {
        let mut fields = split(line);
        let kind: u32 = fields.get(3)?.trim().parse().ok()?;
        let (slider, spinner, hold) = (kind & 2 != 0, kind & 8 != 0, kind & 128 != 0);
        self.set_time(&mut fields, 2);
        if spinner {
            self.set_time(&mut fields, 5);
        } else if hold {
            // The end comes together with the sounds, e.g. `1500:0:0:0:0:`.
            let end = fields.get(5)?;
            let (end, sounds) = end.split_once(':').unwrap_or((end, ""));
            fields[5] = format!("{}:{sounds}", self.time(end)?);
        }
        if self.mirror != Mirror::Off && !spinner && !hold {
            fields[0] = self.mirror.x(&fields[0])?;
            fields[1] = self.mirror.y(&fields[1])?;
            if slider {
                fields[5] = self.mirror.path(fields.get(5)?);
            }
        }
        Some(fields.join(","))
    }

    /// `time,beatLength,...`
    fn timing_point(&self, line: &str, rate: f64) -> Option<String> {
        let mut fields = split(line);
        fields[0] = self.time(&fields[0])?;
        let beat: f64 = fields.get(1)?.trim().parse().ok()?;
        // Negative ones are slider speeds, which don't depend on the BPM.
        if beat > 0.0 && beat.is_finite() {
            fields[1] = (beat / rate).to_string();
        }
        Some(fields.join(","))
    }

    /// Breaks, and the storyboard when it is inside the beatmap.
    fn event(&self, line: &str, rate: f64) -> Option<String> {
        let mut fields = split(line);
        let command = line.starts_with([' ', '_']);
        let name = fields[0].trim_start_matches([' ', '_']).to_owned();
        match (command, name.as_str()) {
            (false, "2" | "Break") => {
                self.set_time(&mut fields, 1);
                self.set_time(&mut fields, 2);
            }
            (false, "3" | "Colour" | "5" | "Sample") => self.set_time(&mut fields, 1),
            (false, "6" | "Animation") => {
                // The file name may have commas too.
                let (start, end) = line.rsplit_once('"')?;
                let mut fields = split(end);
                let delay: f64 = fields.get(4)?.trim().parse().ok()?;
                fields[4] = (delay / rate).to_string();
                return Some(format!("{start}\"{}", fields.join(",")));
            }
            (true, "L") => self.set_time(&mut fields, 1),
            // The end can be empty, which means the same as the start.
            (true, _) => {
                self.set_time(&mut fields, 2);
                self.set_time(&mut fields, 3);
            }
            _ => return None,
        }
        Some(fields.join(","))
    }
}

fn split(line: &str) -> Vec<String> {
    line.split(',').map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu::beatmap_file::Difficulty;

    fn change(rate: f32, mirror: Mirror, first: &str, section: &str, line: &str) -> String {
        let difficulty = Difficulty {
            ar: 9.0,
            od: 8.0,
            cs: 4.0,
            hp: 5.0,
        };
        let changes = Changes {
            rate,
            mirror,
            ..Changes::none(difficulty, 0)
        };
        match Lines::new(first, &changes).change(section, line) {
            Change::Keep => line.to_owned(),
            Change::Drop => "dropped".to_owned(),
            Change::To(line) => line,
        }
    }

    #[test]
    fn every_time_follows_the_rate() {
        for (section, line, expected) in [
            ("[General]", "PreviewTime: 3000", "PreviewTime: 2500"),
            ("[General]", "PreviewTime: -1", "PreviewTime: -1"),
            ("[General]", "AudioLeadIn: 1200", "AudioLeadIn: 1200"),
            ("[Editor]", "Bookmarks: 1200,2400", "Bookmarks: 1000,2000"),
            (
                "[TimingPoints]",
                "-24,300,4,2,1,60,1,0",
                "-20,250,4,2,1,60,1,0",
            ),
            (
                "[TimingPoints]",
                "1200,-50,4,2,1,60,0,1",
                "1000,-50,4,2,1,60,0,1",
            ),
            (
                "[TimingPoints]",
                "1200,NaN,4,2,1,60,0,1",
                "1000,NaN,4,2,1,60,0,1",
            ),
            (
                "[HitObjects]",
                "100,50,1200,5,0,0:0:0:0:",
                "100,50,1000,5,0,0:0:0:0:",
            ),
            (
                "[HitObjects]",
                "1,2,1200,2,0,L|9:9,1,70",
                "1,2,1000,2,0,L|9:9,1,70",
            ),
            (
                "[HitObjects]",
                "256,192,1200,12,0,2400",
                "256,192,1000,12,0,2000",
            ),
            (
                "[HitObjects]",
                "64,192,600,128,0,1200:0:0:",
                "64,192,500,128,0,1000:0:0:",
            ),
            ("[Events]", "2,1200,2400", "2,1000,2000"),
            ("[Events]", "0,0,\"bg, 1.jpg\",0,0", "0,0,\"bg, 1.jpg\",0,0"),
            ("[Events]", "Video,1200,\"v.mp4\"", "dropped"),
            (
                "[Events]",
                "Sample,1200,0,\"a.wav\",70",
                "Sample,1000,0,\"a.wav\",70",
            ),
            (
                "[Events]",
                "Sprite,Pass,Centre,\"a.png\",1200,240",
                "Sprite,Pass,Centre,\"a.png\",1200,240",
            ),
            ("[Events]", " F,0,1200,2400,0,1", " F,0,1000,2000,0,1"),
            ("[Events]", " F,0,1200,,1", " F,0,1000,,1"),
            ("[Events]", " L,1200,10", " L,1000,10"),
            ("[Events]", " T,HitSound,1200,2400", " T,HitSound,1000,2000"),
            (
                "[Events]",
                "Animation,Pass,Centre,\"a,b.png\",320,240,8,60,LoopForever",
                "Animation,Pass,Centre,\"a,b.png\",320,240,8,50,LoopForever",
            ),
            ("[Colours]", "Combo1 : 1200,0,0", "Combo1 : 1200,0,0"),
        ] {
            let new = change(1.2, Mirror::Off, "osu file format v14", section, line);
            assert_eq!(new, expected);
        }
    }

    #[test]
    fn old_beatmaps_keep_their_offset() {
        // osu! plays it at 1224, so it goes to 1020.
        let line = "100,50,1200,1,0";
        let old = change(1.2, Mirror::Off, "osu file format v4", "[HitObjects]", line);
        assert_eq!(old, "100,50,996,1,0");
    }

    #[test]
    fn mirrors_circles_and_sliders_only() {
        for (mirror, line, expected) in [
            (Mirror::Vertical, "100,50,1200,1,0", "100,334,1200,1,0"),
            (Mirror::Horizontal, "100,50,1200,1,0", "412,50,1200,1,0"),
            (
                Mirror::Both,
                "100,50,1200,2,0,B|110:60|-20:400,1,70,2|0,0:0|0:0,0:0:0:0:",
                "412,334,1200,2,0,B|402:324|532:-16,1,70,2|0,0:0|0:0,0:0:0:0:",
            ),
            (
                Mirror::Both,
                "256,192,1200,12,0,2400",
                "256,192,1200,12,0,2400",
            ),
        ] {
            let new = change(1.0, mirror, "osu file format v14", "[HitObjects]", line);
            assert_eq!(new, expected);
        }
    }
}

//! What the head unit has told the driver display to show: the emulator's stand-in for the display keeps it in the
//! run folder as `dim.state` (lines of fields with tabs between; written by ../tool/src/dim.rs, read here by our
//! own few lines so that the two programs share no code). A line that is not understood is left out.
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: u32,
    pub group: u32,
    /// 1 a text, 0 a picture (the unit's item type)
    pub kind: u32,
    pub selectable: bool,
    /// a file in the run folder's `dim/`, or empty
    pub picture: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub app: u32,
    pub id: u32,
    pub template: u32,
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub connected: bool,
    /// the sound area (what plays) and the turn-by-turn area, item by item
    pub sound: Vec<Item>,
    pub turn: Vec<Item>,
    /// the turn area's activation as the unit sent it (0 no route, 1 or 2 a route); None: a state file without it
    pub turn_on: Option<u32>,
    /// how often the unit has closed the app screen
    pub closes: u32,
    pub apps: Vec<Screen>,
    /// notifications and hit lists that show, the newest last
    pub notes: Vec<Screen>,
}

impl Board {
    pub fn parse(t: &str) -> Board {
        let mut b = Board::default();
        for line in t.lines() {
            let f: Vec<&str> = line.splitn(8, '\t').collect();
            let n = |i: usize| f.get(i).and_then(|v| v.parse::<u32>().ok());
            let item = || {
                Some(Item {
                    id: n(2)?,
                    group: n(3)?,
                    kind: n(4)?,
                    selectable: n(5)? != 0,
                    picture: f.get(6)?.to_string(),
                    text: f.get(7)?.to_string(),
                })
            };
            let screen = || {
                let f: Vec<&str> = line.splitn(5, '\t').collect();
                Some(Screen {
                    app: f.get(1)?.parse().ok()?,
                    id: f.get(2)?.parse().ok()?,
                    template: f.get(3)?.parse().ok()?,
                    title: f.get(4)?.to_string(),
                    items: vec![],
                })
            };
            match f[0] {
                "connected" => b.connected = f.get(1) == Some(&"1"),
                "sound" => b.sound.extend(item()),
                "turn" => b.turn.extend(item()),
                "turnon" => b.turn_on = n(1),
                "closes" => b.closes = n(1).unwrap_or(0),
                "app" => b.apps.extend(screen()),
                "note" => b.notes.extend(screen()),
                "appitem" => {
                    if let (Some(s), Some(i)) = (b.apps.last_mut(), item()) {
                        s.items.push(i);
                    }
                }
                "noteitem" => {
                    if let (Some(s), Some(i)) = (b.notes.last_mut(), item()) {
                        s.items.push(i);
                    }
                }
                _ => {}
            }
        }
        b
    }
    /// `live`: only of a unit that runs and whose link to the display is up; a display forgets everything when
    /// the link ends (read), so the board is empty then
    pub fn read(run: &Path, live: bool) -> Board {
        let b = std::fs::read_to_string(run.join("dim.state"))
            .map(|t| Board::parse(&t))
            .unwrap_or_default();
        if live && !(b.connected && run.join("ihu.pid").exists()) {
            return Board::default();
        }
        b
    }
    /// A screen's rows as the display's app menu lists them (read: hmi-templates.md, part 4): one row for each group
    /// number up to the highest; a row's text is the group's first item if that is a text, its picture the
    /// group's second item if that is a picture. Returns (group, text, picture file).
    pub fn rows(s: &Screen) -> Vec<(u32, String, String)> {
        let most = s.items.iter().map(|i| i.group).max().unwrap_or(0).min(64);
        (1..=most)
            .map(|g| {
                let mut of = s.items.iter().filter(|i| i.group == g);
                let text = of
                    .next()
                    .filter(|i| i.kind == 1)
                    .map(|i| i.text.clone())
                    .unwrap_or_default();
                let picture = of
                    .next()
                    .filter(|i| i.kind == 0)
                    .map(|i| i.picture.clone())
                    .unwrap_or_default();
                (g, text, picture)
            })
            .collect()
    }
    /// the text of the n-th item (from 1) of a list, or nothing
    pub fn text(items: &[Item], id: u32) -> &str {
        items
            .iter()
            .find(|i| i.id == id)
            .map_or("", |i| i.text.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_state_file_is_read() {
        let b = Board::parse("connected\t1\nsound\t0\t1\t0\t1\t0\t\tFM radio\nsound\t0\t4\t0\t1\t0\t\t87.5 MHz\nturn\t0\t1\t0\t1\t0\t\tHere\napp\t1\t31\t10\tMedia\nappitem\t1\t1\t1\t1\t1\t\tFM\nappitem\t1\t2\t1\t0\t0\tp.png\t\nsomething new\t1\nnote\t2\t7\t21\tHello\n");
        assert!(b.connected);
        assert_eq!(Board::text(&b.sound, 4), "87.5 MHz");
        assert_eq!(Board::text(&b.sound, 2), "");
        assert_eq!(b.apps.len(), 1);
        assert_eq!(b.apps[0].title, "Media");
        assert_eq!(b.apps[0].items[1].picture, "p.png");
        assert!(b.apps[0].items[0].selectable);
        assert_eq!(
            (b.notes[0].template, b.notes[0].title.as_str()),
            (21, "Hello")
        );
        assert_eq!(Board::parse("rubbish\n\n\tx"), Board::default());
    }
}

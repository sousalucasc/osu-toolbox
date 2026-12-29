//! What is being mixed, what that takes from each skin, and the new skin made
//! of it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::color::{ColorChoices, Colors};
use super::element::{self, ElementId, Font, Group};
use super::{ini, Skin, Target};
use crate::osu::beatmap_file::safe_file_name;
use crate::osu::reader::invalid;

/// What was chosen for a group or an element.
#[derive(Debug, Clone)]
pub enum Choice {
    /// The base's, which an element needs while its group is swapped.
    KeepBase,
    From(Arc<Skin>),
}

/// A base skin, what is taken from other skins and the colors chosen for it.
///
/// What it takes from where is worked out when a choice changes, as the screen
/// asks for it every frame.
#[derive(Debug, Clone)]
pub struct Mix {
    base: Option<Arc<Skin>>,
    swaps: Vec<(Target, Choice)>,
    color_choices: ColorChoices,
    /// The skin of each element, by its place in the table. `None` is the
    /// base, when there is none yet.
    element_sources: Vec<Option<Arc<Skin>>>,
    colors_before_choices: Colors,
    colors: Colors,
}

impl Default for Mix {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Mix {
    pub fn new(base: Option<Arc<Skin>>) -> Self {
        let mut mix = Self {
            base,
            swaps: Vec::new(),
            color_choices: ColorChoices::default(),
            element_sources: Vec::new(),
            colors_before_choices: Colors::default(),
            colors: Colors::default(),
        };
        mix.work_out();
        mix
    }

    pub fn base(&self) -> Option<&Arc<Skin>> {
        self.base.as_ref()
    }

    pub fn set_base(&mut self, base: Arc<Skin>) {
        self.base = Some(base);
        self.work_out();
    }

    pub fn has_swaps(&self) -> bool {
        !self.swaps.is_empty()
    }

    pub fn clear_swaps(&mut self) {
        self.swaps.clear();
        self.work_out();
    }

    /// Takes the group or the element from this skin.
    pub fn choose(&mut self, target: Target, skin: Arc<Skin>) {
        self.remove_swap(target);
        // Choosing the base itself is the same as not swapping, unless an
        // element has to stay apart from its group.
        let is_base = self.base.as_ref().is_some_and(|base| base.dir == skin.dir);
        if !is_base {
            self.swaps.push((target, Choice::From(skin)));
        } else {
            self.keep_base_apart(target);
        }
        self.work_out();
    }

    pub fn back_to_base(&mut self, target: Target) {
        self.remove_swap(target);
        match target {
            Target::Group(group) => {
                for id in group.elements() {
                    self.remove_swap(Target::Element(id));
                }
            }
            // Its group may still be swapped.
            Target::Element(_) => self.keep_base_apart(target),
        }
        self.work_out();
    }

    fn remove_swap(&mut self, target: Target) {
        self.swaps.retain(|(t, _)| *t != target);
        self.work_out();
    }

    fn keep_base_apart(&mut self, target: Target) {
        let is_element = matches!(target, Target::Element(_));
        if is_element && self.other_than_base(target).is_some() {
            self.swaps.push((target, Choice::KeepBase));
        }
    }

    fn choice(&self, target: Target) -> Option<&Choice> {
        let swap = self.swaps.iter().find(|(t, _)| *t == target)?;
        Some(&swap.1)
    }

    /// The skin a group or an element comes from.
    pub fn source(&self, target: Target) -> Option<&Arc<Skin>> {
        match target {
            Target::Element(id) => self.element_sources[id.index()].as_ref(),
            Target::Group(_) => match self.choice(target) {
                Some(Choice::From(skin)) => Some(skin),
                Some(Choice::KeepBase) | None => self.base.as_ref(),
            },
        }
    }

    fn element_source(&self, id: ElementId) -> Option<Arc<Skin>> {
        let element = Target::Element(id);
        match self.choice(element) {
            Some(Choice::From(skin)) => Some(skin.clone()),
            Some(Choice::KeepBase) => self.base.clone(),
            None => self.source(Target::Group(id.element().group)).cloned(),
        }
    }

    /// The source, if it is not the base.
    pub fn other_than_base(&self, target: Target) -> Option<&Arc<Skin>> {
        let base = self.base.as_ref();
        let source = self.source(target);
        source.filter(|skin| base.is_none_or(|base| base.dir != skin.dir))
    }

    /// Whether anything of the group, or the element, is not the base's.
    pub fn differs(&self, target: Target) -> bool {
        let is_other = |target| self.other_than_base(target).is_some();
        match target {
            Target::Element(_) => is_other(target),
            Target::Group(group) => {
                let mut elements = group.elements().map(Target::Element);
                is_other(target) || elements.any(is_other)
            }
        }
    }

    /// How many elements of the group don't come from where the group does.
    pub fn elements_from_elsewhere(&self, group: Group) -> usize {
        let of_group = self.source(Target::Group(group)).map(|s| &s.dir);
        let elsewhere = group.elements().filter(|id| {
            let source = self.source(Target::Element(*id));
            source.map(|s| &s.dir) != of_group
        });
        elsewhere.count()
    }

    pub fn changed_groups(&self) -> usize {
        let groups = Group::ALL.into_iter();
        groups
            .filter(|group| self.differs(Target::Group(*group)))
            .count()
    }

    /// The changed groups, the colors counting as one more.
    pub fn changed_parts(&self) -> usize {
        let colors_changed = self.count_changed_colors() > 0;
        self.changed_groups() + usize::from(colors_changed)
    }

    pub fn count_changed_colors(&self) -> usize {
        self.color_choices
            .count_changed(&self.colors_before_choices)
    }

    /// The colors of the result.
    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    /// The colors of the base with the swaps, as some parts bring their own.
    pub fn colors_before_choices(&self) -> &Colors {
        &self.colors_before_choices
    }

    pub fn color_choices(&self) -> &ColorChoices {
        &self.color_choices
    }

    pub fn edit_colors(&mut self, edit: impl FnOnce(&mut ColorChoices)) {
        edit(&mut self.color_choices);
        self.colors = self.color_choices.applied_to(&self.colors_before_choices);
    }

    /// The same choices with the skins as they were just read, without those
    /// that are gone.
    pub fn with_skins_from(&self, skins: &[Arc<Skin>]) -> Mix {
        let find = |old: &Arc<Skin>| skins.iter().find(|s| s.dir == old.dir).cloned();
        let still_there = |(target, choice): &(Target, Choice)| {
            let choice = match choice {
                Choice::KeepBase => Choice::KeepBase,
                Choice::From(skin) => Choice::From(find(skin)?),
            };
            Some((*target, choice))
        };
        let mut mix = Self {
            base: self.base.as_ref().and_then(find),
            swaps: self.swaps.iter().filter_map(still_there).collect(),
            ..self.clone()
        };
        mix.work_out();
        mix
    }

    fn work_out(&mut self) {
        self.element_sources = ElementId::all().map(|id| self.element_source(id)).collect();
        self.colors_before_choices = self.base.as_ref().map_or_else(Colors::default, |base| {
            let plan = SwapPlan::new(self, base);
            Colors::read(&plan.ini_with_swapped_options(base.ini.clone()))
        });
        self.colors = self.color_choices.applied_to(&self.colors_before_choices);
    }

    #[cfg(test)]
    pub fn of_swaps(base: &Skin, swaps: &[(Target, &Skin)]) -> Mix {
        let mut mix = Mix::new(Some(Arc::new(base.clone())));
        for (target, skin) in swaps {
            let choice = if skin.dir == base.dir {
                Choice::KeepBase
            } else {
                Choice::From(Arc::new((*skin).clone()))
            };
            mix.swaps.push((*target, choice));
        }
        mix.work_out();
        mix
    }
}

/// What a mix takes from other skins, and where it goes in the result.
pub(super) struct SwapPlan<'a> {
    base: &'a Skin,
    /// Groups swapped as a whole, for the options that are about the group.
    swapped_groups: Vec<(Group, &'a Skin)>,
    /// For each element, the skin that replaces what the base has.
    replacements: Vec<Option<&'a Skin>>,
    /// Fonts that have to be copied under another prefix.
    renamed: Vec<(Font, String)>,
}

/// A file a swap brings, and where it goes.
pub(super) struct FileCopy<'a> {
    pub skin: &'a Skin,
    pub from: &'a str,
    pub to: String,
}

impl<'a> SwapPlan<'a> {
    /// `base` is the mix's own, or the same skin read again.
    pub fn new(mix: &'a Mix, base: &'a Skin) -> Self {
        let other = |skin: &'a Arc<Skin>| (skin.dir != base.dir).then_some(&**skin);
        let swapped_group = |(target, choice): &'a (Target, Choice)| match (target, choice) {
            (Target::Group(group), Choice::From(skin)) => Some((*group, other(skin)?)),
            _ => None,
        };
        let replacement = |source: &'a Option<Arc<Skin>>| source.as_ref().and_then(other);
        let mut plan = Self {
            base,
            swapped_groups: mix.swaps.iter().filter_map(swapped_group).collect(),
            replacements: mix.element_sources.iter().map(replacement).collect(),
            renamed: Vec::new(),
        };
        plan.renamed = plan.fonts_to_rename();
        plan
    }

    fn replacement(&self, id: ElementId) -> Option<&'a Skin> {
        self.replacements[id.index()]
    }

    /// Fonts are told apart only by the prefix of their files. A swapped font
    /// whose prefix another font of the result already uses, for other images,
    /// would change that one too.
    fn fonts_to_rename(&self) -> Vec<(Font, String)> {
        let fonts = || ElementId::all().filter_map(|id| Some((id, id.element().font()?)));
        let mut used_prefixes: Vec<(String, &Path)> = fonts()
            .filter(|(id, _)| self.replacement(*id).is_none())
            .map(|(_, font)| {
                let prefix = self.base.fonts().prefix(font).to_owned();
                (prefix, self.base.dir.as_path())
            })
            .collect();
        let mut renamed = Vec::new();
        for (id, font) in fonts() {
            let Some(skin) = self.replacement(id) else {
                continue;
            };
            let prefix = skin.fonts().prefix(font).to_owned();
            let clashes = used_prefixes
                .iter()
                .any(|(used, dir)| *used == prefix && *dir != skin.dir);
            if clashes {
                renamed.push((font, own_prefix(font).to_owned()));
            } else {
                used_prefixes.push((prefix, skin.dir.as_path()));
            }
        }
        renamed
    }

    fn new_prefix(&self, font: Font) -> Option<&str> {
        let renamed = self.renamed.iter().find(|(f, _)| *f == font);
        renamed.map(|(_, prefix)| prefix.as_str())
    }

    /// The files that the swaps bring.
    pub fn copies(&self) -> Vec<FileCopy<'a>> {
        let mut donors: Vec<&Skin> = Vec::new();
        for skin in self.replacements.iter().flatten() {
            if !donors.iter().any(|donor| donor.dir == skin.dir) {
                donors.push(skin);
            }
        }
        let mut copies = Vec::new();
        for skin in donors {
            for file in &skin.files {
                for id in element::elements_of_file(file, skin.fonts()) {
                    if self.replacement(id).is_some_and(|s| s.dir == skin.dir) {
                        copies.push(FileCopy {
                            skin,
                            from: file,
                            to: self.destination(id, file),
                        });
                    }
                }
            }
        }
        copies
    }

    fn destination(&self, id: ElementId, file: &str) -> String {
        let prefix = id.element().font().and_then(|font| self.new_prefix(font));
        match (prefix, file.rfind('-')) {
            (Some(prefix), Some(dash)) => format!("{prefix}{}", &file[dash..]),
            _ => file.to_owned(),
        }
    }

    /// Whether the swaps take the place of this file of the base.
    pub fn replaces(&self, file: &str) -> bool {
        let mut owners = element::elements_of_file(file, self.base.fonts()).peekable();
        // A shared font file stays while one of its fonts does.
        owners.peek().is_some() && owners.all(|id| self.replacement(id).is_some())
    }

    pub fn ini_with_swapped_options(&self, mut ini: String) -> String {
        let mut take = |keys: &[&str], skin: &Skin| {
            for key in keys {
                ini = ini::set(&ini, key, ini::get(&skin.ini, key));
            }
        };
        for &(group, skin) in &self.swapped_groups {
            take(group.ini_keys(), skin);
        }
        for id in ElementId::all() {
            if let Some(skin) = self.replacement(id) {
                take(id.element().ini_keys, skin);
            }
        }
        for (font, prefix) in &self.renamed {
            ini = ini::set(&ini, font.prefix_key(), Some(prefix));
        }
        ini
    }
}

/// The prefix given to a font that can't keep its own.
fn own_prefix(font: Font) -> &'static str {
    match font {
        Font::Circle => "toolbox-numbers",
        Font::Score => "toolbox-score",
        Font::Combo => "toolbox-combo",
    }
}

/// Creates the folder `name` with the mix in it. The source skins are not
/// changed, and an existing skin is never overwritten.
pub fn create_skin(osu_dir: &Path, name: &str, mix: &Mix) -> io::Result<PathBuf> {
    let Some(base) = mix.base() else {
        return Err(invalid("choose a base skin"));
    };
    let folder = safe_file_name(name);
    if folder.is_empty() {
        return Err(invalid("choose a name for the skin"));
    }
    let target = osu_dir.join("Skins").join(&folder);
    std::fs::create_dir(&target)?;

    let result = copy_parts(&target, &folder, mix, base);
    if result.is_err() {
        // Only the folder created just above, so no half-made skin is left.
        let _ = std::fs::remove_dir_all(&target);
    }
    result.map(|()| target)
}

fn copy_parts(target: &Path, name: &str, mix: &Mix, base: &Skin) -> io::Result<()> {
    let plan = SwapPlan::new(mix, base);
    // What is swapped in goes first: if two names clash, it wins.
    for copy in plan.copies() {
        copy_new(copy.skin, copy.from, &target.join(copy.to))?;
    }
    for file in &base.files {
        if !plan.replaces(file) && !file.eq_ignore_ascii_case("skin.ini") {
            copy_new(base, file, &target.join(file))?;
        }
    }

    let ini = ini::set(&base.ini_or_default(), "Name", Some(name));
    let ini = mix
        .color_choices()
        .apply(plan.ini_with_swapped_options(ini));
    std::fs::write(
        target.join("skin.ini"),
        ini::encode(&ini, base.ini_encoding),
    )
}

fn copy_new(skin: &Skin, file: &str, to: &Path) -> io::Result<()> {
    if to.exists() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(skin.dir.join(file), to).map(drop)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{element, element_of_font, make};
    use super::*;

    #[test]
    fn a_new_skin_keeps_the_bytes_of_an_ini_that_is_not_utf8() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &["cursor.png"]);
        std::fs::write(base.dir.join("skin.ini"), b"[General]\nAuthor: Jos\xe9\n").unwrap();
        let base = Skin::load(base.dir).unwrap();

        let out = create_skin(root.path(), "new", &Mix::of_swaps(&base, &[])).unwrap();

        let ini = std::fs::read(out.join("skin.ini")).unwrap();
        let author = b"Author: Jos\xe9\r\n";
        assert!(ini.windows(author.len()).any(|w| w == author), "{ini:?}");
    }

    #[test]
    fn a_skin_without_an_ini_is_mixed_as_the_latest_version() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &["cursor.png"]);
        std::fs::remove_file(base.dir.join("skin.ini")).unwrap();
        let base = Skin::load(base.dir).unwrap();

        let out = create_skin(root.path(), "new", &Mix::of_swaps(&base, &[])).unwrap();

        let ini = std::fs::read_to_string(out.join("skin.ini")).unwrap();
        assert_eq!(ini::get(&ini, "Version"), Some("latest"));
    }

    #[test]
    fn mixes_parts_without_touching_sources() {
        let root = std::env::temp_dir().join(format!("osu-toolbox-skin-{}", std::process::id()));
        let base = make(
            &root,
            "base",
            "[General]\nName: base\nCursorRotate: 1\n[Fonts]\nHitCirclePrefix: default\n[Mania]\nKeys: 4\n",
            &["cursor.png", "default-1.png", "hitcircle.png", "hit300.png", "menu-back.png", "x.psd"],
        );
        let other = make(
            &root,
            "other",
            "[Fonts]\nHitCirclePrefix: Fonts\\num // font\n",
            &[
                "cursor@2x.png",
                "Fonts/num-1.png",
                "hitcircle.png",
                "normal-hitnormal.wav",
            ],
        );
        assert_eq!(other.count(Target::Group(Group::HitCircles)), 2);

        let swaps = [
            (Target::Group(Group::HitCircles), &other),
            (Target::Group(Group::Cursor), &other),
        ];
        let out = create_skin(&root, "new: skin", &Mix::of_swaps(&base, &swaps)).unwrap();
        let from = |file: &str| std::fs::read_to_string(out.join(file)).ok();
        assert_eq!(out.file_name().unwrap(), "new skin");
        assert_eq!(from("hitcircle.png").as_deref(), Some("other"));
        assert_eq!(from("Fonts/num-1.png").as_deref(), Some("other"));
        assert_eq!(from("cursor@2x.png").as_deref(), Some("other"));
        assert_eq!(from("cursor.png"), None, "the old cursor must not remain");
        assert_eq!(from("default-1.png"), None);
        assert_eq!(from("hit300.png").as_deref(), Some("base"));
        assert_eq!(from("menu-back.png").as_deref(), Some("base"));
        assert_eq!(
            from("normal-hitnormal.wav"),
            None,
            "sounds were not swapped"
        );
        assert_eq!(from("x.psd"), None);

        let ini = from("skin.ini").unwrap();
        assert_eq!(ini::get(&ini, "Name"), Some("new skin"));
        assert_eq!(ini::get(&ini, "HitCirclePrefix"), Some("Fonts\\num"));
        assert_eq!(ini::get(&ini, "CursorRotate"), None);
        assert!(ini.contains("Keys: 4"));

        // Same name again: an error, and the existing skin is still there.
        let again = create_skin(&root, "new skin", &Mix::of_swaps(&base, &[])).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(from("hitcircle.png").as_deref(), Some("other"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Who each file of the folder came from, or `None` if it isn't there.
    fn origin(skin_dir: &Path) -> impl Fn(&str) -> Option<String> + '_ {
        |file| std::fs::read_to_string(skin_dir.join(file)).ok()
    }

    const CURSORS: [&str; 2] = ["cursor.png", "cursortrail.png"];

    #[test]
    fn an_element_choice_wins_over_its_group_in_any_order() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &CURSORS);
        let a = make(
            root.path(),
            "a",
            "[General]\nCursorTrailRotate: 0\n",
            &CURSORS,
        );
        let b = make(
            root.path(),
            "b",
            "[General]\nCursorTrailRotate: 1\n",
            &CURSORS,
        );
        let group = (Target::Group(Group::Cursor), &a);
        let trail = (element("cursortrail"), &b);

        for (name, swaps) in [("one", [group, trail]), ("two", [trail, group])] {
            let out = create_skin(root.path(), name, &Mix::of_swaps(&base, &swaps)).unwrap();
            let from = origin(&out);
            assert_eq!(from("cursor.png").as_deref(), Some("a"));
            assert_eq!(from("cursortrail.png").as_deref(), Some("b"));
            let ini = from("skin.ini").unwrap();
            assert_eq!(ini::get(&ini, "CursorTrailRotate"), Some("1"));
        }
    }

    #[test]
    fn an_element_can_stay_the_base_one_while_its_group_is_swapped() {
        let root = tempfile::tempdir().unwrap();
        let base = make(
            root.path(),
            "base",
            "[General]\nCursorRotate: 0\n",
            &CURSORS,
        );
        let a = make(
            root.path(),
            "a",
            "[General]\nCursorTrailRotate: 0\n",
            &CURSORS,
        );
        let swaps = [
            (Target::Group(Group::Cursor), &a),
            (element("cursor"), &base),
        ];

        let out = create_skin(root.path(), "new", &Mix::of_swaps(&base, &swaps)).unwrap();

        let from = origin(&out);
        assert_eq!(from("cursor.png").as_deref(), Some("base"));
        assert_eq!(from("cursortrail.png").as_deref(), Some("a"));
        let ini = from("skin.ini").unwrap();
        assert_eq!(ini::get(&ini, "CursorRotate"), Some("0"));
        assert_eq!(ini::get(&ini, "CursorTrailRotate"), Some("0"));
    }

    #[test]
    fn one_element_moves_only_its_files_and_its_ini_keys() {
        let root = tempfile::tempdir().unwrap();
        let base = make(
            root.path(),
            "base",
            "[General]\nSliderBallFlip: 1\n[Colours]\nSliderBorder: 1,1,1\n",
            &["sliderb0.png", "sliderb1.png", "sliderfollowcircle.png"],
        );
        let other = make(
            root.path(),
            "other",
            "[Colours]\nSliderBall: 2,2,2\nSliderBorder: 3,3,3\n",
            &["sliderb.png", "sliderfollowcircle.png"],
        );

        let out = create_skin(
            root.path(),
            "new",
            &Mix::of_swaps(&base, &[(element("sliderb"), &other)]),
        )
        .unwrap();

        let from = origin(&out);
        assert_eq!(from("sliderb.png").as_deref(), Some("other"));
        assert_eq!(from("sliderb0.png"), None);
        assert_eq!(from("sliderb1.png"), None);
        assert_eq!(from("sliderfollowcircle.png").as_deref(), Some("base"));
        let ini = from("skin.ini").unwrap();
        assert_eq!(ini::get(&ini, "SliderBall"), Some("2,2,2"));
        assert_eq!(ini::get(&ini, "SliderBallFlip"), None);
        assert_eq!(ini::get(&ini, "SliderBorder"), Some("1,1,1"));
    }

    #[test]
    fn one_of_two_fonts_that_share_files_is_copied_under_a_name_of_its_own() {
        let root = tempfile::tempdir().unwrap();
        // Both fonts of both skins are the default "score".
        let base = make(root.path(), "base", "", &["score-0.png"]);
        let other = make(root.path(), "other", "", &["score-0@2x.png"]);

        let swaps = [(element_of_font(Font::Score), &other)];
        let out = create_skin(root.path(), "new", &Mix::of_swaps(&base, &swaps)).unwrap();

        let from = origin(&out);
        assert_eq!(from("toolbox-score-0@2x.png").as_deref(), Some("other"));
        assert_eq!(from("score-0.png").as_deref(), Some("base"), "the combo's");
        assert_eq!(from("score-0@2x.png"), None);
        let ini = from("skin.ini").unwrap();
        assert_eq!(ini::get(&ini, "ScorePrefix"), Some("toolbox-score"));
        assert_eq!(ini::get(&ini, "ComboPrefix"), None);
    }

    #[test]
    fn fonts_that_share_files_stay_shared_when_they_move_together() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &["score-0.png"]);
        let other = make(root.path(), "other", "", &["score-0.png"]);

        let swaps = [(Target::Group(Group::Score), &other)];
        let out = create_skin(root.path(), "new", &Mix::of_swaps(&base, &swaps)).unwrap();

        let from = origin(&out);
        assert_eq!(from("score-0.png").as_deref(), Some("other"));
        assert_eq!(from("toolbox-score-0.png"), None);
        assert_eq!(ini::get(&from("skin.ini").unwrap(), "ScorePrefix"), None);
    }
}

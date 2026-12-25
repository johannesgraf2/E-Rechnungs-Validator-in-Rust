//! Farbräume, Muster und Farbprofile.

use super::content::{Content, Resource, Resources};
use super::{Kind, Label, Load, Value, Walk, missing, too_deep};
use crate::pdf::{Dict, File, NULL, Object, Stream, latin1};

/// Tiefer verschachtelte Farbräume und Angaben dazu kommen nicht vor.
const MAX_DEPTH: usize = 50;

/// Farbe, mit der ein Inhalt gerade malt.
#[derive(Clone, Copy)]
pub(super) enum Color<'a> {
    /// Keine, weil es den Farbraum oder das Muster nicht gibt. Gemalt wird dann in Grau.
    Unset,
    Gray,
    Rgb,
    Cmyk,
    /// Farbraum aus den Hilfsmitteln.
    Space(&'a Object, Scope<'a>),
    /// Muster, von denen noch keines gewählt ist. Dahinter kann ein Farbraum für Muster ohne eigene Farbe
    /// stehen (`[/Pattern /DeviceRGB]`).
    Patterns(Option<(&'a Object, Scope<'a>)>),
    /// Muster aus den Hilfsmitteln.
    Pattern(&'a Object),
}

/// Was ein Farbraum nur mit Namen nennt, gilt dort, wo er selbst steht, nicht dort, wo ihn jemand benutzt.
#[derive(Clone, Copy, Default)]
pub(super) struct Scope<'a> {
    /// Hilfsmittel, in denen der Farbraum steht.
    place: Option<&'a Dict>,
    /// Steht er für eine Gerätefarbe ein (`/DefaultRGB`)? Nennt er dann selbst eine, ersetzt sie niemand mehr.
    is_default: bool,
}

/// Soll eine Farbe andere überdrucken (`OP` oder `op`), und wie (`OPM`)?
#[derive(Clone, Copy, Default)]
pub(super) struct Overprint {
    pub on: bool,
    pub mode: i64,
}

/// Angaben am Anfang eines Farbprofils (ICC.1, 7.2). Was hinter dem Ende läge, fehlt.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct IccProfile {
    class: Option<String>,
    space: Option<String>,
    version: Option<f64>,
}

impl<'a> Scope<'a> {
    pub fn new(place: Option<&'a Dict>) -> Scope<'a> {
        Scope { place, is_default: false }
    }

    /// Für die Grundfarbe einer Farbtabelle und einzelne Sonderfarben gelten die Ersatzfarbräume auch dann.
    fn nested(self) -> Scope<'a> {
        Scope { is_default: false, ..self }
    }

    /// Farbraum mit diesem Namen.
    fn find(self, file: &'a File<'a>, name: &[u8]) -> Option<&'a Object> {
        file.dict(self.place?, "ColorSpace")?.get(name)
    }
}

impl<'a> Color<'a> {
    /// Farbraum, den ein Inhalt mit Namen nennt, und ob er nicht beim Inhalt selbst steht. Ein anderer Name für
    /// eine Gerätefarbe gilt nicht als geerbt.
    pub fn used(file: &'a File<'a>, name: &[u8], resources: Resources<'a>) -> Option<(Color<'a>, bool)> {
        if name == b"Pattern" {
            return Some((Color::Patterns(None), resources.inherited));
        }
        if Color::device(name).is_some() {
            return Some((Color::named(file, name, Scope::new(resources.own), 0)?, false));
        }
        let Resource { object, place, is_inherited } = resources.find(file, "ColorSpace", name)?;
        let color = Color::of(file, object, Scope::new(Some(place)), 0)?;
        Some((color, is_inherited && !matches!(color, Color::Gray | Color::Rgb | Color::Cmyk)))
    }

    /// Farbraum, den ein anderer Farbraum mit Namen nennt.
    fn named(file: &'a File<'a>, name: &[u8], scope: Scope<'a>, depth: usize) -> Option<Color<'a>> {
        if let Some(device) = Color::device(name) {
            return device.replaced(file, scope);
        }
        if name == b"Pattern" {
            return Some(Color::Patterns(None));
        }
        Color::of(file, scope.find(file, name).filter(|_| depth < MAX_DEPTH)?, scope, depth + 1)
    }

    /// Farbe, die ein Farbraum in der Datei bedeutet. `None`, wenn er nur ein Name ist, den es nicht gibt.
    fn of(file: &'a File<'a>, object: &'a Object, scope: Scope<'a>, depth: usize) -> Option<Color<'a>> {
        match file.list(object).as_slice() {
            [Object::Name(name)] => Color::named(file, name, scope, depth),
            [family, base @ ..] if family.is("Pattern") => {
                Some(Color::Patterns(base.first().map(|base| (*base, scope))))
            }
            [inner @ Object::Array(_)] if depth < MAX_DEPTH => Color::of(file, inner, scope, depth + 1),
            _ => Some(Color::Space(object, scope)),
        }
    }

    /// Farbe, mit der ein Muster beginnt, wenn es ein Inhalt in diesem Farbraum wählt.
    pub fn base(self, file: &'a File<'a>) -> Option<Color<'a>> {
        let Color::Patterns(Some((space, scope))) = self else { return None };
        is_color_space(file, space, scope, 0).then(|| Color::of(file, space, scope, 0))?
    }

    fn device(name: &[u8]) -> Option<Color<'a>> {
        match name {
            b"DeviceGray" => Some(Color::Gray),
            b"DeviceRGB" => Some(Color::Rgb),
            b"DeviceCMYK" => Some(Color::Cmyk),
            _ => None,
        }
    }

    /// Farbe, die eine Anweisung für Gerätefarben wählt (`rg`).
    pub fn or_default(self, file: &'a File<'a>, scope: Scope<'a>) -> Color<'a> {
        self.replaced(file, scope).unwrap_or(self)
    }

    /// Für Gerätefarben kann ein anderer Farbraum festgelegt sein (ISO 32000-1, 8.6.5.6). `None`, wenn dort etwas
    /// steht, das keiner ist: Dann ist für veraPDF auch der Name der Gerätefarbe keiner.
    fn replaced(self, file: &'a File<'a>, scope: Scope<'a>) -> Option<Color<'a>> {
        let name: &[u8] = match self {
            Color::Gray => b"DefaultGray",
            Color::Rgb => b"DefaultRGB",
            Color::Cmyk => b"DefaultCMYK",
            _ => return Some(self),
        };
        let Some(space) = scope.find(file, name).filter(|_| !scope.is_default) else { return Some(self) };
        let inside = Scope { is_default: true, ..scope };
        is_color_space(file, space, inside, 0).then(|| Color::of(file, space, inside, 0))?
    }
}

impl IccProfile {
    /// Liest ein Profil, das in `file` steckt.
    pub fn read(file: &File, data: &[u8]) -> Load<IccProfile> {
        check_texts(file, data)?;
        Ok(IccProfile {
            class: data.get(12..16).map(latin1),
            space: data.get(16..20).map(latin1),
            version: data.get(8..10).map(|version| {
                // Die zweite Zahl steht hinter dem Punkt, auch wenn sie zweistellig ist: 4.15
                let minor = f64::from(version[1] >> 4);
                f64::from(version[0]) + minor / if minor < 10.0 { 10.0 } else { 100.0 }
            }),
        })
    }

    /// Anzahl der Farbkanäle; `None`, wenn das Profil keinen bekannten Farbraum nennt.
    pub fn channels(&self) -> Option<u32> {
        match self.space.as_deref()? {
            "GRAY" => Some(1),
            "RGB " | "CMY " | "HSV " | "HLS " | "XYZ " | "Lab " | "Luv " | "YCbr" | "Yxy " => Some(3),
            "CMYK" => Some(4),
            // „2CLR“ bis „FCLR“
            space => space.strip_suffix("CLR")?.chars().next()?.to_digit(16).filter(|channels| *channels > 1),
        }
    }
}

/// veraPDF liest auch, wie ein Profil heißt und wem es gehört. An einer unmöglichen Länge scheitert dabei die ganze
/// Prüfung.
fn check_texts(file: &File, data: &[u8]) -> Load<()> {
    let number = |at: usize| {
        let bytes = data.get(at..).and_then(|rest| rest.first_chunk());
        bytes.map_or(0, |bytes| u32::from_be_bytes(*bytes) as usize)
    };
    let entries = (132..data.len()).step_by(12).take(number(128));
    for entry in entries {
        let is_copyright = data[entry..].starts_with(b"cprt");
        if !is_copyright && !data[entry..].starts_with(b"desc") {
            continue;
        }
        let (start, size) = (number(entry + 4), number(entry + 8));
        let is_damaged = match data.get(start..start.saturating_add(4)) {
            Some(b"desc") => number(start + 8) > data.len(),
            // Mehrere Sprachen, je mit Länge und Stelle des Texts
            Some(b"mluc") => {
                let count = number(start + 8).min(data.len() / 12);
                file.spend(count)?;
                (0..count).any(|index| number(start + 20 + 12 * index) > data.len())
            }
            // Ein einfacher Text. Vier Bytes davon nennen seine Art.
            Some(_) if is_copyright => matches!(size, 1..4) || size > data.len(),
            _ => false,
        };
        if is_damaged {
            return Err(file.suspect("Ein Farbprofil im PDF ist beschädigt."));
        }
    }
    Ok(())
}

impl<'a> Walk<'a> {
    /// Farbe zum Füllen oder für Linien.
    pub(super) fn color(&mut self, link: &'static str, color: Color<'a>, content: &mut Content<'a>) -> Load<()> {
        match color {
            Color::Space(object, scope) => self.color_space_or_gray(link, 0, object, scope, content.overprint, 0),
            Color::Pattern(object) => self.pattern(link, object, content),
            Color::Patterns(_) => Ok(()),
            Color::Unset | Color::Gray => self.device_color(link, 0, Kind::PDDeviceGray),
            Color::Rgb => self.device_color(link, 0, Kind::PDDeviceRGB),
            Color::Cmyk => self.device_color(link, 0, Kind::PDDeviceCMYK),
        }
    }

    fn device_color(&mut self, link: &'static str, index: usize, kind: Kind) -> Load<()> {
        self.at(link, index, Label::None, |walk| walk.check(kind, &|name| missing(name)))
    }

    /// Farbraum an einer Stelle, an der ohne einen brauchbaren Grau gilt.
    pub(super) fn color_space_or_gray(
        &mut self,
        link: &'static str,
        index: usize,
        object: &Object,
        scope: Scope<'a>,
        overprint: Overprint,
        depth: usize,
    ) -> Load<()> {
        if self.color_space(link, index, object, scope, overprint, depth)? {
            return Ok(());
        }
        self.device_color(link, index, Kind::PDDeviceGray)
    }

    /// Prüft einen Farbraum; `false`, wenn es keiner ist.
    pub(super) fn color_space(
        &mut self,
        link: &'static str,
        index: usize,
        object: &Object,
        scope: Scope<'a>,
        overprint: Overprint,
        depth: usize,
    ) -> Load<bool> {
        let file = self.file;
        if depth == MAX_DEPTH {
            return too_deep();
        }
        let list = match file.resolve(object) {
            Object::Name(name) => {
                let kind = match Color::named(file, name, scope, 0) {
                    Some(Color::Space(object, scope)) => {
                        return self.color_space(link, index, object, scope, overprint, depth + 1);
                    }
                    Some(Color::Gray) => Kind::PDDeviceGray,
                    Some(Color::Rgb) => Kind::PDDeviceRGB,
                    Some(Color::Cmyk) => Kind::PDDeviceCMYK,
                    Some(Color::Patterns(_) | Color::Pattern(_)) => return Ok(true),
                    Some(Color::Unset) | None => return Ok(false),
                };
                return self.device_color(link, index, kind).map(|()| true);
            }
            // Eine Liste mit nur einem Eintrag bedeutet dasselbe wie dieser.
            Object::Array(list) if list.len() == 1 => {
                return self.color_space(link, index, &list[0], scope, overprint, depth + 1);
            }
            other => other.array().unwrap_or_default(),
        };
        let [family, parts @ ..] = list else { return Ok(false) };
        let part = |i: usize| parts.get(i).unwrap_or(&NULL);
        match file.resolve(family).name().unwrap_or_default() {
            b"CalGray" | b"CalRGB" | b"Lab" | b"Pattern" => Ok(()),
            b"CalCMYK" => self.device_color(link, index, Kind::PDDeviceCMYK),
            b"ICCBased" => {
                // Ohne Profil gibt es nichts zu prüfen.
                let Some(stream) = file.resolve(part(0)).stream() else { return Ok(true) };
                let is_cmyk = file.get(&stream.dict, "N").integer() == Some(4);
                let profile = self.icc_profile(stream)?;
                self.icc_based(link, index, object, &profile, is_cmyk, overprint)
            }
            b"Indexed" => self.once(link, index, object, "PDIndexed", |walk| {
                walk.color_space_or_gray("base", 0, part(0), scope.nested(), overprint, depth + 1)
            }),
            b"Separation" => self.once(link, index, object, "PDSeparation", |walk| {
                walk.check_separation(parts, scope)?;
                walk.function("tintTransform", 0, part(2), 0)?;
                walk.color_space_or_gray("alternate", 0, part(1), scope, overprint, depth + 1)?;
                let Some(name) = file.resolve(part(0)).name() else { return Ok(()) };
                walk.at("colorantName", 0, Label::None, |walk| walk.unicode_name(name))
            }),
            b"DeviceN" => {
                self.once(link, index, object, "PDDeviceN", |walk| walk.device_n(parts, scope, overprint, depth))
            }
            _ => return Ok(false),
        }
        .map(|()| true)
    }

    /// Farbraum aus einem Farbprofil; `object` ist seine Stelle in der Datei.
    pub(super) fn icc_based(
        &mut self,
        link: &'static str,
        index: usize,
        object: &Object,
        profile: &IccProfile,
        is_cmyk: bool,
        overprint: Overprint,
    ) -> Load<()> {
        let check = |walk: &mut Self| {
            walk.at("iccProfile", 0, Label::None, |walk| {
                walk.check(Kind::ICCInputProfile, &|name| profile_property(profile, name))
            })
        };
        if !is_cmyk {
            return self.once(link, index, object, "PDICCBased", check);
        }
        let Overprint { on, mode } = overprint;
        let id = format!("{} {mode} {on}", object.key().map_or("null".into(), |key| key.to_string()));
        if !self.first(&id)? {
            return Ok(());
        }
        self.at(link, index, Label::Text(id), |walk| {
            walk.check(Kind::PDICCBasedCMYK, &|name| match name {
                "overprintFlag" => on.into(),
                "OPM" => mode.into(),
                other => missing(other),
            })?;
            check(walk)
        })
    }

    /// Liest den Anfang eines Farbprofils.
    fn icc_profile(&mut self, stream: &Stream) -> Load<IccProfile> {
        if let Some(known) = self.profiles.get(&stream.key) {
            return Ok(known.clone());
        }
        let profile = IccProfile::read(self.file, &self.file.content(stream)?)?;
        self.profiles.insert(stream.key, profile.clone());
        Ok(profile)
    }

    /// Farbprofil einer Ausgabebedingung.
    pub(super) fn output_profile(&mut self, intent: &'a Dict, subtype: Option<&str>) -> Load<()> {
        let Some(stream) = self.file.get(intent, "DestOutputProfile").stream() else { return Ok(()) };
        let profile = self.icc_profile(stream)?;
        self.at("destProfile", 0, Label::None, |walk| {
            walk.check(Kind::ICCOutputProfile, &|name| match name {
                "S" => subtype.map(String::from).into(),
                other => profile_property(&profile, other),
            })
        })
    }

    /// Zu einem Farbnamen müssen überall dieselbe Umrechnung und derselbe Ersatzfarbraum gehören.
    fn check_separation(&mut self, parts: &[Object], scope: Scope<'a>) -> Load<()> {
        let file = self.file;
        let part = |i: usize| parts.get(i).unwrap_or(&NULL);
        let name = file.resolve(part(0)).name().unwrap_or_default().to_vec();
        file.spend(name.len() / 4)?;
        // Ein Name steht für den Farbraum, den er hier meint.
        let device = |name: &str| Object::Name(name.into());
        let (gray, rgb, cmyk) = (device("DeviceGray"), device("DeviceRGB"), device("DeviceCMYK"));
        let alternate = match file.list(part(1)).as_slice() {
            [other @ Object::Name(name)] => match Color::named(file, name, scope, 0) {
                Some(Color::Space(object, _)) => object,
                Some(Color::Gray) => &gray,
                Some(Color::Rgb) => &rgb,
                Some(Color::Cmyk) => &cmyk,
                _ => other,
            },
            _ => part(1),
        };
        // Eine fehlende Umrechnung ist etwas anderes als `null`.
        let tint = parts.get(2);
        let consistent = match self.separations.get(&name) {
            Some((known, known_tint)) => {
                let same_tint = match (known_tint, tint) {
                    (Some(known), Some(tint)) => same(file, known, tint, 0),
                    (known, tint) => known.is_none() && tint.is_none(),
                };
                same_tint && same(file, known, alternate, 0)
            }
            None => {
                self.separations.insert(name, (alternate.clone(), tint.cloned()));
                true
            }
        };
        self.check(Kind::PDSeparation, &|_| consistent.into())
    }

    fn device_n(&mut self, parts: &[Object], scope: Scope<'a>, overprint: Overprint, depth: usize) -> Load<()> {
        let file = self.file;
        let part = |i: usize| parts.get(i).unwrap_or(&NULL);
        let names = file.resolve(part(0)).array().unwrap_or_default();
        let attributes = file.resolve(part(3)).dict();
        let colorants = attributes.and_then(|attributes| file.dict(attributes, "Colorants"));
        let process = attributes.and_then(|attributes| file.dict(attributes, "Process"));
        let components = process.and_then(|process| file.array(process, "Components")).unwrap_or_default();
        let known = |name: &Object| {
            let name = file.resolve(name).name().unwrap_or_default();
            name == b"None"
                || colorants.is_some_and(|colorants| colorants.get(name).is_some())
                || components.iter().any(|component| file.resolve(component).name() == Some(name))
        };
        self.check(Kind::PDDeviceN, &|name| match name {
            "nrComponents" => names.len().into(),
            "areColorantsPresent" => names.iter().all(known).into(),
            other => missing(other),
        })?;
        self.function("tintTransform", 0, part(2), 0)?;
        self.color_space_or_gray("alternate", 0, part(1), scope, overprint, depth + 1)?;
        for (i, name) in names.iter().enumerate() {
            let Some(name) = file.resolve(name).name() else { continue };
            self.at("colorantNames", i, Label::None, |walk| walk.unicode_name(name))?;
        }
        for (i, (_, colorant)) in colorants.into_iter().flat_map(Dict::iter).enumerate() {
            self.color_space_or_gray("Colorants", i, colorant, scope.nested(), overprint, depth + 1)?;
        }
        if let Some(process) = process {
            self.color_space("processColor", 0, process.raw("ColorSpace"), scope, overprint, depth + 1)?;
        }
        Ok(())
    }

    /// Muster, mit dem ein Inhalt füllt.
    fn pattern(&mut self, link: &'static str, object: &'a Object, content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        let Some(dict) = file.resolve(object).dict() else { return Ok(()) };
        if file.get(dict, "PatternType").integer() == Some(2) {
            return self.once(link, 0, object, "PDShadingPattern", |walk| {
                walk.shading("shading", dict.raw("Shading"), Scope::default(), content.overprint)
            });
        }
        self.once(link, 0, object, "PDTilingPattern", |walk| {
            walk.content("contentStream", 0, object, content.resources.inner(file, dict), content.pattern(file, dict))
        })
    }

    /// Farbverlauf. Was sein Farbraum mit Namen nennt, gilt dort, wo der Verlauf eingetragen ist.
    pub(super) fn shading(
        &mut self,
        link: &'static str,
        object: &'a Object,
        scope: Scope<'a>,
        overprint: Overprint,
    ) -> Load<()> {
        let Some(dict) = self.file.resolve(object).dict() else { return Ok(()) };
        self.once(link, 0, object, "PDShading", |walk| {
            walk.color_space("colorSpace", 0, dict.raw("ColorSpace"), scope, overprint, 0).map(|_| ())
        })
    }
}

fn profile_property<'v>(profile: &IccProfile, name: &str) -> Value<'v> {
    match name {
        "deviceClass" => profile.class.clone().into(),
        "colorSpace" => profile.space.clone().into(),
        "version" => profile.version.into(),
        other => missing(other),
    }
}

/// Ist das ein Farbraum?
pub(super) fn is_color_space<'a>(file: &'a File<'a>, object: &Object, scope: Scope<'a>, depth: usize) -> bool {
    match file.resolve(object) {
        Object::Name(name) if name == b"Pattern" => true,
        Object::Name(name) => match Color::device(name) {
            Some(device) => device.replaced(file, scope).is_some(),
            None => {
                let found = scope.find(file, name).filter(|_| depth < MAX_DEPTH);
                found.is_some_and(|found| is_color_space(file, found, scope, depth + 1))
            }
        },
        Object::Array(list) if list.len() == 1 => depth < MAX_DEPTH && is_color_space(file, &list[0], scope, depth + 1),
        Object::Array(list) => matches!(
            list.first().and_then(|family| file.resolve(family).name()),
            Some(
                b"CalGray"
                    | b"CalRGB"
                    | b"CalCMYK"
                    | b"Lab"
                    | b"ICCBased"
                    | b"Indexed"
                    | b"Separation"
                    | b"DeviceN"
                    | b"Pattern"
            )
        ),
        _ => false,
    }
}

/// Bedeuten zwei Objekte dasselbe? Für veraPDF ist ein Verweis nur einem Verweis gleich, außer in Listen.
fn same(file: &File, a: &Object, b: &Object, depth: usize) -> bool {
    let is_reference = |object| matches!(object, &Object::Ref(_));
    is_reference(a) == is_reference(b) && same_value(file, a, b, depth)
}

fn same_value(file: &File, a: &Object, b: &Object, depth: usize) -> bool {
    if a.key().is_some() && a.key() == b.key() {
        return true;
    }
    if depth == MAX_DEPTH {
        file.suspect("Farbräume im PDF sind zu tief verschachtelt.");
        return false;
    }
    match (file.resolve(a), file.resolve(b)) {
        (Object::Array(a), Object::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(file, a, b, depth + 1))
        }
        (Object::Dict(a), Object::Dict(b)) => same_entries(file, a, b, depth),
        (Object::Stream(a), Object::Stream(b)) => {
            file.spend(a.data.len() / 64).is_ok()
                && same_entries(file, &a.dict, &b.dict, depth)
                && file.data[a.data.clone()] == file.data[b.data.clone()]
        }
        // Ein Verweis ins Leere ist etwas anderes als einer auf `null`.
        (x @ Object::Null, y @ Object::Null) => {
            a.key().is_none() || b.key().is_none() || std::ptr::eq(x, &NULL) == std::ptr::eq(y, &NULL)
        }
        (a, b) => a == b,
    }
}

fn same_entries(file: &File, a: &Dict, b: &Dict, depth: usize) -> bool {
    a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same(file, a, b, depth + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::tests::empty;

    #[test]
    fn liest_den_kopf_von_farbprofilen() {
        let file = empty();
        let profile = |major, minor| {
            let mut data = [0; 128];
            data[8..10].copy_from_slice(&[major, minor]);
            data[12..20].copy_from_slice(b"mntrRGB ");
            data
        };
        let read = |major, minor| IccProfile::read(&file, &profile(major, minor)).unwrap().version;
        assert_eq!([read(2, 0x10), read(4, 0x40), read(4, 0xF0)], [Some(2.1), Some(4.4), Some(4.15)]);
        // Jede Angabe zählt für sich, soweit die Daten reichen.
        let cut = IccProfile::read(&file, &profile(4, 0x40)[..16]).unwrap();
        assert_eq!((cut.class.as_deref(), cut.space, cut.version), (Some("mntr"), None, Some(4.4)));
    }

    #[test]
    fn unmoegliche_texte_in_farbprofilen() {
        let file = empty();
        let is_read = |tag: &[u8; 4], size: [u8; 4], content: &[u8]| {
            let header = [&[0; 131][..], &[1], tag, &[0, 0, 0, 144], &size, content].concat();
            IccProfile::read(&file, &header).is_ok()
        };
        let is_readable = |tag: &[u8; 4], content: &[u8]| is_read(tag, [0, 0, 0, 99], content);
        // In Version 2 steht vor dem Text seine Länge, danach gibt es ihn in mehreren Sprachen.
        let old = |length: u32| [b"desc\0\0\0\0", &length.to_be_bytes()[..], b"sRGB\0"].concat();
        let new = |length: u32| {
            let languages = [b"deDE\0\0\0\x08\0\0\0\x28enUS", &length.to_be_bytes()[..], b"\0\0\0\x28"].concat();
            [b"mluc\0\0\0\0\0\0\0\x02\0\0\0\x0C", &languages[..], b"\0s\0R\0G\0B"].concat()
        };
        assert!(is_readable(b"desc", &old(5)) && is_readable(b"cprt", &new(8)));
        for length in [1000, 1 << 31, u32::MAX] {
            assert!(!is_readable(b"desc", &old(length)) && !is_readable(b"cprt", &new(length)));
            // Andere Marken liest veraPDF nicht.
            assert!(is_readable(b"dmnd", &old(length)));
        }
        assert!(is_readable(b"desc", b"") && is_readable(b"desc", b"text\0\0\0\0sRGB\0"));
        // Nur hier kommt es auf die Länge an, die in der Liste der Marken steht.
        for (size, is_clean) in
            [(0, true), (1, false), (3, false), (4, true), (13, true), (1 << 24, false), (!0, false)]
        {
            let is_read = |tag| is_read(tag, u32::to_be_bytes(size), b"text\0\0\0\0sRGB\0");
            assert_eq!((is_read(b"cprt"), is_read(b"desc")), (is_clean, true), "{size}");
        }
    }
}

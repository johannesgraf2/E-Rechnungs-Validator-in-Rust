//! Erweiterter Grafikzustand (ExtGState), Raster (Halftones), Funktionen und Bilder.

use super::color::{Color, IccProfile, Scope};
use super::content::{Content, State, is_font};
use super::font::FontUse;
use super::jpeg2000::Jpeg2000;
use super::{Kind, Label, Load, Value, Walk, missing, too_deep};
use crate::pdf::lexer::{Lexer, Token};
use crate::pdf::{Dict, EMPTY, File, NULL, Object, latin1};

/// Tiefer verschachtelte Raster und Funktionen kommen nicht vor.
const MAX_DEPTH: usize = 32;

impl<'a> State<'a> {
    /// Übernimmt, was ein erweiterter Grafikzustand festlegt.
    pub fn apply(&mut self, file: &'a File<'a>, dict: &'a Dict) {
        if let Some(on) = file.get(dict, "OP").bool() {
            (self.stroke_overprint, self.fill_overprint) = (on, on);
        }
        self.fill_overprint = file.get(dict, "op").bool().unwrap_or(self.fill_overprint);
        self.overprint_mode = file.get(dict, "OPM").integer().unwrap_or(self.overprint_mode);
        if let Some([font, ..]) = file.array(dict, "Font")
            && is_font(file, font)
        {
            self.font = Some(FontUse { object: font, owner: Some(dict), passing: false });
        }
        let alpha = |key: &str, current: bool| file.get(dict, key).number().map_or(current, |alpha| alpha < 1.0);
        self.fill_alpha = alpha("ca", self.fill_alpha);
        self.stroke_alpha = alpha("CA", self.stroke_alpha);
        // Anders als in der Norm gelten Mischverfahren und Maske nur, bis der nächste Zustand gewählt ist.
        self.blended = is_blended(file, dict.raw("BM"));
        self.masked = file.get(dict, "SMask").dict().is_some();
    }
}

/// Mischt dieses Verfahren (`/BM`) Farben mit dem Untergrund? Für veraPDF tut das alles außer `/Normal`.
fn is_blended(file: &File, mode: &Object) -> bool {
    match file.resolve(mode) {
        Object::Null => mode.key().is_some(),
        Object::Array(modes) if modes.len() == 1 => {
            matches!(file.resolve(&modes[0]), only @ Object::Name(_) if !only.is("Normal"))
        }
        mode => !mode.is("Normal"),
    }
}

impl<'a> Walk<'a> {
    /// Erweiterter Grafikzustand aus den Hilfsmitteln.
    pub(super) fn graphics_state(&mut self, link: &'static str, object: &'a Object) -> Load<()> {
        let file = self.file;
        // Was kein Wörterbuch ist, legt nichts fest, zählt aber mit.
        let dict = file.resolve(object).dict().unwrap_or(&EMPTY);
        self.once(link, 0, object, "PDExtGState", |walk| {
            walk.check(Kind::PDExtGState, &|name| match name {
                "containsTR" => dict.has("TR").into(),
                "containsTR2" => dict.has("TR2").into(),
                "containsHTP" => dict.has("HTP").into(),
                "TR2NameValue" => file.get(dict, "TR2").name().map(latin1).into(),
                other => missing(other),
            })?;
            walk.halftone("HT", 0, dict.raw("HT"), None, 0)?;
            // Von mehreren Mischverfahren zählt das erste.
            if let Some(mode) = file.list(dict.raw("BM")).first() {
                walk.name("bm", Kind::CosBM, mode)?;
            }
            walk.name("RI", Kind::CosRenderingIntent, file.get(dict, "RI"))?;
            // Je Farbauszug kann eine eigene Funktion dastehen.
            let functions = ["TR", "TR2"].into_iter().flat_map(|key| match file.get(dict, key) {
                Object::Array(functions) => functions.iter().collect(),
                _ => vec![dict.raw(key)],
            });
            let functions = functions.filter(|function| file.resolve(function).dict().is_some());
            for (i, function) in functions.enumerate() {
                walk.function("customFunctions", i, function, 0)?;
            }
            Ok(())
        })
    }

    fn halftone(
        &mut self,
        link: &'static str,
        index: usize,
        object: &'a Object,
        colorant: Option<&'a [u8]>,
        depth: usize,
    ) -> Load<()> {
        let file = self.file;
        let Some(dict) = file.resolve(object).dict() else { return Ok(()) };
        if depth == MAX_DEPTH {
            return too_deep();
        }
        let kind = file.get(dict, "HalftoneType").integer();
        self.once(link, index, object, "PDHalftone", |walk| {
            walk.check(Kind::PDHalftone, &|name| match name {
                "HalftoneType" => kind.into(),
                "HalftoneName" => file.get(dict, "HalftoneName").string().map(latin1).into(),
                "colorantName" => colorant.map(latin1).into(),
                "TransferFunction" => match file.get(dict, "TransferFunction") {
                    Object::Null => Value::Null,
                    Object::Name(name) => latin1(name).into(),
                    _ => "Custom".into(),
                },
                other => missing(other),
            })?;
            walk.function("customFunction", 0, dict.raw("TransferFunction"), 0)?;
            if kind != Some(5) {
                return Ok(());
            }
            let colorants = dict.iter().filter(|(key, _)| !matches!(*key, b"Type" | b"HalftoneType" | b"HalftoneName"));
            for (i, (colorant, object)) in colorants.enumerate() {
                walk.halftone("halftones", i, object, Some(colorant), depth + 1)?;
            }
            Ok(())
        })
    }

    /// Funktionen, die Zahlen umrechnen. Zu prüfen gibt es nur bei denen in PostScript etwas.
    pub(super) fn function(&mut self, link: &'static str, index: usize, object: &Object, depth: usize) -> Load<()> {
        let file = self.file;
        let resolved = file.resolve(object);
        let Some(dict) = resolved.dict() else { return Ok(()) };
        if depth == MAX_DEPTH {
            return too_deep();
        }
        self.once(link, index, object, "PDFunction", |walk| {
            match (file.get(dict, "FunctionType").integer(), resolved) {
                (Some(3), _) => {
                    for (i, part) in file.array(dict, "Functions").unwrap_or_default().iter().enumerate() {
                        walk.function("Functions", i, part, depth + 1)?;
                    }
                    Ok(())
                }
                (Some(4), Object::Stream(stream)) => {
                    let data = file.content(stream)?;
                    let mut lexer = Lexer::new(&data, 0);
                    let mut count = 0;
                    loop {
                        let object = match lexer.token()? {
                            Token::End => return Ok(()),
                            Token::Word(b"{" | b"}") => continue,
                            Token::Word(name) => Object::Name(name.to_vec()),
                            Token::Object(object) => object,
                        };
                        walk.at("operators", count, Label::None, |walk| walk.object(&object))?;
                        count += 1;
                    }
                }
                _ => Ok(()),
            }
        })
    }

    /// Ein Bild aus den Hilfsmitteln; `kind` nennt seine Rolle (`PDXImage`, `PDSMaskImage`, `PDMaskImage`).
    pub(super) fn image(
        &mut self,
        link: &'static str,
        index: usize,
        object: &'a Object,
        kind: &'static str,
        content: &mut Content<'a>,
    ) -> Load<()> {
        let file = self.file;
        let Some(dict) = file.resolve(object).dict() else { return Ok(()) };
        self.once(link, index, object, kind, |walk| {
            walk.check_image(if kind == "PDMaskImage" { Kind::PDMaskImage } else { Kind::PDXImage }, dict)?;
            // Ist das Bild noch einmal verpackt, bleibt der Kopf auch bei veraPDF ungelesen.
            let filters = file.filters(dict);
            let is_jpeg = filters.iter().any(|filter| filter.name == "JPXDecode");
            let stream = file.resolve(object).stream().filter(|_| is_jpeg);
            let data = stream.map(|stream| file.packed(stream, &filters)).transpose()?;
            let jpeg = data.as_deref().map(Jpeg2000::read);
            // Auch Profile, die nicht gelten, liest veraPDF.
            for profile in jpeg.iter().flat_map(Jpeg2000::profiles) {
                IccProfile::read(file, profile)?;
            }
            // Masken haben keine Farbe.
            if kind == "PDXImage" {
                walk.image_color(dict, dict.raw("ColorSpace"), jpeg.as_ref(), content)?;
                for (i, alternate) in file.array(dict, "Alternates").unwrap_or_default().iter().enumerate() {
                    let Some(alternate) = file.resolve(alternate).dict() else { continue };
                    walk.image("Alternates", i, alternate.raw("Image"), "PDXImage", content)?;
                }
            }
            walk.name("Intent", Kind::CosRenderingIntent, file.get(dict, "Intent"))?;
            if let Some(found) = jpeg {
                walk.at("jpxStream", 0, Label::None, |walk| {
                    walk.check(Kind::JPEG2000, &|name| match name {
                        "hasColorSpace" => dict.has("ColorSpace").into(),
                        other => found.property(other),
                    })
                })?;
            }
            // Anders als das Bild selbst müssen Masken Datenströme sein.
            for (link, kind) in [("SMask", "PDSMaskImage"), ("Mask", "PDMaskImage")] {
                if file.get(dict, link).stream().is_some() {
                    walk.image(link, 0, dict.raw(link), kind, content)?;
                }
            }
            Ok(())
        })
    }

    /// Ein Bild, das direkt im Inhalt steht.
    pub(super) fn inline_image(&mut self, dict: &Dict, content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        let either = |long: &str, short: &str| dict.get(short).unwrap_or(dict.raw(long));
        let mut full = Dict::default();
        for (key, short) in [("Interpolate", "I"), ("ImageMask", "IM"), ("BitsPerComponent", "BPC")] {
            full.insert(key.into(), either(key, short).clone());
        }
        self.at("inlineImage", 0, Label::None, |walk| {
            walk.check_image(Kind::PDXImage, &full)?;
            for (i, filter) in file.list(either("Filter", "F")).into_iter().enumerate() {
                let Some(name) = filter.name() else { continue };
                walk.at("F", i, Label::None, |walk| walk.check(Kind::CosIIFilter, &|_| latin1(name).into()))?;
            }
            let space = full_name(either("ColorSpace", "CS"));
            if file.get(&full, "ImageMask").bool() == Some(true) {
                walk.image_color(&full, &space, None, content)?;
            } else {
                match file.list(&space).as_slice() {
                    // Unbekannte Namen zählen hier als Grau und geerbte nicht als geerbt.
                    [Object::Name(name)] => {
                        let color = Color::used(file, name, content.resources).map_or(Color::Gray, |(color, _)| color);
                        walk.color("imageCS", color, content)?;
                    }
                    _ => {
                        let scope = Scope::new(content.resources.own);
                        walk.color_space_or_gray("imageCS", 0, &space, scope, content.overprint, 0)?;
                    }
                }
            }
            walk.name("Intent", Kind::CosRenderingIntent, file.get(dict, "Intent"))
        })
    }

    /// Farbraum eines Bilds. Ein Bild, das nur angibt, wo Farbe hinkommt, nimmt die aktuelle Farbe.
    fn image_color(
        &mut self,
        dict: &Dict,
        space: &Object,
        jpeg: Option<&Jpeg2000>,
        content: &mut Content<'a>,
    ) -> Load<()> {
        let file = self.file;
        if file.get(dict, "ImageMask").bool() == Some(true) {
            return match content.state.fill {
                Color::Unset => Ok(()),
                color => self.color("imageCS", color, content),
            };
        }
        let scope = Scope::new(content.resources.own);
        if let [Object::Name(name)] = file.list(space).as_slice() {
            return content.color_space(file, name).map_or(Ok(()), |color| self.color("imageCS", color, content));
        }
        match (file.resolve(space), jpeg) {
            (Object::Array(_), _) | (_, None) => {
                self.color_space("imageCS", 0, space, scope, content.overprint, 0).map(|_| ())
            }
            // Ohne Angabe gilt der Farbraum, den das Bild selbst nennt.
            (_, Some(jpeg)) if jpeg.is_cmyk() => self.color("imageCS", Color::Cmyk.or_default(file, scope), content),
            (_, Some(jpeg)) => {
                let profile = IccProfile::read(file, jpeg.profile().unwrap_or_default())?;
                let Some(channels) = profile.channels() else { return Ok(()) };
                self.icc_based("imageCS", 0, &NULL, &profile, channels == 4, content.overprint)
            }
        }
    }

    fn check_image(&mut self, kind: Kind, dict: &Dict) -> Load<()> {
        let file = self.file;
        self.check(kind, &|name| match name {
            "Subtype" => file.get(dict, name).name().map(latin1).into(),
            "containsAlternates" => dict.has("Alternates").into(),
            "containsOPI" => dict.has("OPI").into(),
            "Interpolate" => (file.get(dict, name).bool() == Some(true)).into(),
            "isMask" => (kind == Kind::PDMaskImage).into(),
            "BitsPerComponent" => file.get(dict, name).integer().into(),
            other => missing(other),
        })
    }
}

/// Schreibt die Abkürzung für einen Farbraum aus, wie sie in Bildern direkt im Inhalt stehen darf. In einer
/// Liste wie `[/I /RGB …]` versteht veraPDF die Abkürzungen nicht.
fn full_name(space: &Object) -> Object {
    match space.name() {
        Some(b"G") => Object::Name(b"DeviceGray".to_vec()),
        Some(b"RGB") => Object::Name(b"DeviceRGB".to_vec()),
        Some(b"CMYK") => Object::Name(b"DeviceCMYK".to_vec()),
        _ => space.clone(),
    }
}

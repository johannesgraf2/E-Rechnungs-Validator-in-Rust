//! Struktur des Dokuments: welche Abschnitte Überschriften, Absätze, Tabellen usw. sind (Tagged PDF,
//! ISO 32000-1, 14.7 und 14.8).

use super::{Kind, Label, Load, Walk, missing, too_deep};
use crate::pdf::{Dict, File, Object, latin1};
use std::collections::HashSet;

/// Tiefer verschachtelte Strukturen kommen nicht vor.
const MAX_DEPTH: usize = 500;

/// Die Strukturtypen aus ISO 32000-1, 14.8.4.
const STANDARD_TYPES: [&[u8]; 49] = [
    b"Document",
    b"Part",
    b"Art",
    b"Sect",
    b"Div",
    b"BlockQuote",
    b"Caption",
    b"TOC",
    b"TOCI",
    b"Index",
    b"NonStruct",
    b"Private",
    b"P",
    b"H",
    b"H1",
    b"H2",
    b"H3",
    b"H4",
    b"H5",
    b"H6",
    b"L",
    b"LI",
    b"Lbl",
    b"LBody",
    b"Table",
    b"TR",
    b"TH",
    b"TD",
    b"THead",
    b"TBody",
    b"TFoot",
    b"Span",
    b"Quote",
    b"Note",
    b"Reference",
    b"BibEntry",
    b"Code",
    b"Link",
    b"Annot",
    b"Ruby",
    b"RB",
    b"RT",
    b"RP",
    b"Warichu",
    b"WT",
    b"WP",
    b"Figure",
    b"Formula",
    b"Form",
];

/// Warum ein Element keinen Strukturtyp aus der Norm hat.
struct NonStandard {
    /// Der Name führt zu keinem Strukturtyp aus der Norm.
    unmapped: bool,
    /// Die Zuordnungen führen im Kreis.
    circular: bool,
    /// Der Name selbst steht in der Norm, die Datei ordnet ihm aber einen anderen zu.
    remapped: bool,
}

impl<'a> Walk<'a> {
    pub(super) fn structure(&mut self, catalog: &'a Dict) -> Load<()> {
        let file = self.file;
        let object = catalog.raw("StructTreeRoot");
        let Some(root) = file.resolve(object).dict() else { return Ok(()) };
        let roles = file.dict(root, "RoleMap");
        self.once("StructTreeRoot", 0, object, "PDStructTreeRoot", |walk| {
            let roles_named = roles.into_iter().flat_map(Dict::iter);
            let roles_named = roles_named.filter_map(|(name, role)| Some([name, file.resolve(role).name()?]));
            for (i, name) in roles_named.flatten().enumerate() {
                walk.at("roleMapNames", i, Label::None, |walk| walk.unicode_name(name))?;
            }
            walk.structure_elements(root, roles, 0)
        })
    }

    /// Elemente, die unmittelbar in einem anderen stecken. Daneben stehen dort Verweise auf Inhalte.
    fn structure_elements(&mut self, parent: &'a Dict, roles: Option<&'a Dict>, depth: usize) -> Load<()> {
        let file = self.file;
        if depth == MAX_DEPTH {
            return too_deep();
        }
        let kids = parent.raw("K");
        let kids = if let Object::Array(kids) = file.resolve(kids) { kids } else { std::slice::from_ref(kids) };
        let elements = kids.iter().filter_map(|kid| match file.resolve(kid) {
            Object::Dict(dict) => Some((kid, dict)),
            _ => None,
        });
        let elements =
            elements.filter(|(_, dict)| file.get(dict, "Type").name().is_none_or(|kind| kind == b"StructElem"));
        for (i, (object, element)) in elements.enumerate() {
            self.structure_element(i, object, element, roles, depth)?;
        }
        Ok(())
    }

    fn structure_element(
        &mut self,
        index: usize,
        object: &'a Object,
        element: &'a Dict,
        roles: Option<&'a Dict>,
        depth: usize,
    ) -> Load<()> {
        let file = self.file;
        let name = file.get(element, "S").name();
        file.spend(name.map_or(0, <[u8]>::len))?;
        // Elemente ohne Nummer unterscheidet nur ihr Name; von gleichen zählt das erste.
        if object.key().is_none() && !self.first(&format!("StructElem {:?}", name.map(latin1)))? {
            return Ok(());
        }
        self.once("K", index, object, "PDStructElem", |walk| {
            walk.associate(element.raw("AF"));
            if let Some(found) = NonStandard::find(file, name, roles)? {
                let name = name.map(latin1);
                walk.check(Kind::SENonStandard, &|property| match property {
                    "isNotMappedToStandardType" => found.unmapped.into(),
                    "circularMappingExist" => name.is_some().then_some(found.circular).into(),
                    "remappedStandardType" => name.clone().filter(|_| found.remapped).into(),
                    "valueS" => name.clone().into(),
                    other => missing(other),
                })?;
            }
            if let Some(name) = name {
                walk.at("S", 0, Label::None, |walk| walk.unicode_name(name))?;
            }
            walk.language(element)?;
            for (link, key) in [("actualText", "ActualText"), ("alt", "Alt")] {
                if let Object::String(text) = file.get(element, key) {
                    walk.at(link, 0, Label::None, |walk| walk.string(Kind::CosString, text))?;
                }
            }
            walk.structure_elements(element, roles, depth + 1)
        })
    }

    /// Nennt das Strukturelement zu einem markierten Abschnitt den Wortlaut (`/ActualText`)? `parents` ist die
    /// Nummer des Inhalts, `mark` die des Abschnitts darin.
    pub(super) fn names_text(&mut self, parents: Option<i64>, mark: i64) -> bool {
        let file = self.file;
        let mut element = || {
            let elements = self.structure_parent(parents)?.array()?;
            file.resolve(elements.get(usize::try_from(mark).ok()?)?).dict()
        };
        element().is_some_and(|element| file.get(element, "ActualText").string().is_some())
    }

    /// Strukturelement, zu dem eine Anmerkung oder ein Bild gehört, oder die Liste der Elemente zu einem Inhalt.
    /// `number` steht dort als `/StructParent` oder `/StructParents`.
    pub(super) fn structure_parent(&mut self, number: Option<i64>) -> Option<&'a Object> {
        let file = self.file;
        let parents = self.structure_parents.get_or_insert_with(|| {
            let root = file.dict(file.catalog(), "StructTreeRoot");
            root.map(|root| file.number_tree(root.raw("ParentTree"))).unwrap_or_default()
        });
        parents.get(&number?).map(|object| file.resolve(object))
    }
}

impl NonStandard {
    /// `None`, wenn ein Element einen Strukturtyp aus der Norm hat. `roles` ordnet anderen Namen einen zu, auch
    /// über mehrere Schritte.
    fn find(file: &File, name: Option<&[u8]>, roles: Option<&Dict>) -> Load<Option<NonStandard>> {
        let is_standard = |name: &[u8]| STANDARD_TYPES.contains(&name);
        let Some(name) = name else {
            return Ok(Some(NonStandard { unmapped: true, circular: false, remapped: false }));
        };
        let mut seen = HashSet::from([name]);
        let mut current = name;
        let mut circular = false;
        while let Some(role) = roles.and_then(|roles| file.resolve(roles.get(current)?).name()) {
            file.spend(10 + role.len() / 4)?;
            if !seen.insert(role) {
                circular = true;
                break;
            }
            if is_standard(role) {
                return Ok(None);
            }
            current = role;
        }
        let remapped = is_standard(name);
        // Ein Name aus der Norm, der höchstens sich selbst zugeordnet ist, behält seine Bedeutung.
        if remapped && seen.len() == 1 {
            return Ok(None);
        }
        Ok(Some(NonStandard { unmapped: !circular && !remapped, circular, remapped }))
    }
}

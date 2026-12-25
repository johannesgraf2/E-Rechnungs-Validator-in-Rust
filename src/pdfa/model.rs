//! Welche Objekte und Eigenschaften die Regeln ansprechen können.
//!
//! Namen und Bedeutung stammen aus dem Modell von veraPDF, auf das sich die Prüfprofile beziehen.
//! Hier steht nur, was der Prüfkern ermittelt. Verlangt ein Profil mehr, lädt es nicht.

macro_rules! kinds {
    ($($kind:ident $(: $parent:ident)? { $($property:ident)* })*) => {
        /// Art eines Objekts.
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Kind { $($kind,)* }

        impl Kind {
            pub const ALL: &[Kind] = &[$(Kind::$kind,)*];

            pub fn name(self) -> &'static str {
                match self { $(Kind::$kind => stringify!($kind),)* }
            }

            /// Oberart; auch deren Regeln gelten.
            pub fn parent(self) -> Option<Kind> {
                match self { $(Kind::$kind => kinds!(@parent $($parent)?),)* }
            }

            /// Eigenschaften, die zu denen der Oberart hinzukommen.
            pub fn own_properties(self) -> &'static [&'static str] {
                match self { $(Kind::$kind => &[$(stringify!($property),)*],)* }
            }
        }
    };
    (@parent) => { None };
    (@parent $parent:ident) => { Some(Kind::$parent) };
}

kinds! {
    // Aufbau der Datei
    CosDocument {
        nrIndirects headerOffset header headerByte1 headerByte2 headerByte3 headerByte4 lastID postEOFDataSize
        NeedsRendering Marked MarkInfo Requirements
    }
    CosXRef { xrefEOLMarkersComplyPDFA }
    CosTrailer { isEncrypted }
    CosIndirect { spacingCompliesPDFA }
    CosInteger { intValue }
    CosReal { realValue }
    CosString { value isHex containsOnlyHex hexCount }
    CosLang: CosString { unicodeValue }
    CosName { internalRepresentation }
    CosUnicodeName: CosName { isValidUtf8 unicodeValue }
    CosFilter: CosName { decodeParms }
    CosIIFilter: CosName {}
    CosRenderingIntent: CosName {}
    CosBM: CosName {}
    CosBBox { top bottom left right }
    CosStream {
        Length realLength F FFilter FDecodeParms keysString streamKeywordCRLFCompliant endstreamKeywordEOLCompliant
    }
    CosFileSpecification { containsEF F UF AFRelationship isAssociatedFile }
    EmbeddedFile { Subtype }

    // Dokument, Seiten, Anmerkungen, Formulare
    PDDocument { containsAA containsMetadata containsStructTreeRoot containsAlternatePresentations }
    PDPage { containsAA containsPresSteps containsTransparency containsGroupCS }
    OutputIntents { sameOutputProfileIndirect outputProfileIndirects }
    PDOutputIntent { S containsDestOutputProfileRef }
    PDPerms { entries }
    PDSignature { doesByteRangeCoverEntireDocument }
    PDSigRef { permsContainDocMDP entries }
    PKCSDataObject { SignerInfoCount signingCertificatePresent }
    PDOCConfig { Name hasDuplicateName OCGsNotContainedInOrder AS }
    PDAction { S }
    PDNamedAction: PDAction { N }
    PDAnnot { Subtype F AP N_type FT containsAppearances width height }
    PDWidgetAnnot: PDAnnot { containsA containsAA entries }
    PDAcroForm { NeedAppearances containsXFA }
    PDFormField { containsAA }

    // Seiteninhalt
    PDContentStream { inheritedResourceNames }
    Op_Undefined { name }
    Op_q_gsave { nestingLevel }
    PDExtGState { containsTR containsTR2 TR2NameValue containsHTP }
    PDHalftone { HalftoneType HalftoneName colorantName TransferFunction }
    PDXObject { Subtype }
    PDXForm: PDXObject { Subtype2 containsPS containsOPI containsRef }
    PDXImage: PDXObject { containsAlternates containsOPI Interpolate isMask BitsPerComponent }
    PDMaskImage: PDXImage {}
    JPEG2000 {
        nrColorChannels nrColorSpaceSpecs nrColorSpacesWithApproxField colrMethod colrEnumCS bitDepth bpccBoxPresent
        hasColorSpace
    }

    // Farben
    PDDeviceGray {}
    PDDeviceRGB {}
    PDDeviceCMYK {}
    PDICCBasedCMYK { overprintFlag OPM }
    PDSeparation { areTintAndAlternateConsistent }
    PDDeviceN { nrComponents areColorantsPresent }
    ICCInputProfile { deviceClass colorSpace version }
    ICCOutputProfile { deviceClass colorSpace version S }

    // Schriften
    PDFont { Type Subtype fontName fontFileSubtype renderingMode containsFontFile }
    PDSimpleFont: PDFont { isStandard FirstChar LastChar Widths_size }
    PDType1Font: PDSimpleFont { CharSet charSetListsAllGlyphs }
    PDTrueTypeFont: PDSimpleFont { isSymbolic Encoding containsDifferences differencesAreUnicodeCompliant }
    PDType0Font: PDFont {
        cmapName CMapOrdering CMapRegistry CMapSupplement CIDFontOrdering CIDFontRegistry CIDFontSupplement
    }
    PDCIDFont: PDFont { CIDToGIDMap containsCIDSet cidSetListsAllGlyphs }
    PDCMap { CMapName containsEmbeddedFile }
    PDReferencedCMap: PDCMap {}
    CMapFile { WMode dictWMode maximalCID }
    TrueTypeFontProgram { isSymbolic cmap30Present nrCmaps }
    Glyph {
        name widthFromDictionary widthFromFontProgram isGlyphPresent toUnicode renderingMode unicodePUA
        actualTextPresent
    }

    // Metadaten
    XMPPackage { bytes encoding isSerializationValid actualEncoding }
    MainXMPPackage: XMPPackage { containsPDFAIdentification }
    PDFAIdentification { part conformance partPrefix conformancePrefix amdPrefix corrPrefix }
    XMPProperty {
        isPredefinedInXMP2005 isDefinedInMainPackage isDefinedInCurrentPackage isValueTypeCorrect predefinedType
    }
    ExtensionSchemasContainer { prefix isValidBag }
    ExtensionSchemaObject { containsUndefinedFields undefinedFields }
    ExtensionSchemaDefinition: ExtensionSchemaObject {
        isSchemaValidText schemaPrefix isNamespaceURIValidURI namespaceURIPrefix isPrefixValidText prefixPrefix
        isPropertyValidSeq propertyPrefix isValueTypeValidSeq valueTypePrefix
    }
    ExtensionSchemaProperty: ExtensionSchemaObject {
        isNameValidText namePrefix isValueTypeValidText isValueTypeDefined valueTypePrefix isCategoryValidText category
        categoryPrefix isDescriptionValidText descriptionPrefix
    }
    ExtensionSchemaValueType: ExtensionSchemaObject {
        isTypeValidText typePrefix isNamespaceURIValidURI namespaceURIPrefix isPrefixValidText prefixPrefix
        isDescriptionValidText descriptionPrefix isFieldValidSeq fieldPrefix
    }
    ExtensionSchemaField: ExtensionSchemaObject {
        isNameValidText namePrefix isValueTypeValidText isValueTypeDefined valueTypePrefix isDescriptionValidText
        descriptionPrefix
    }

    // Struktur
    SENonStandard { isNotMappedToStandardType valueS circularMappingExist remappedStandardType }
}

impl Kind {
    pub fn named(name: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|kind| kind.name() == name)
    }

    /// Die Art selbst und alle Oberarten.
    pub fn line(self) -> impl Iterator<Item = Kind> {
        std::iter::successors(Some(self), |kind| kind.parent())
    }

    pub fn has(self, property: &str) -> bool {
        self.line().any(|kind| kind.own_properties().contains(&property))
    }
}

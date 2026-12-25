//! Eigenschaften, die jeder kennt: Sie stehen in der XMP-Spezifikation von 2005 und in ISO 19005-3, 6.6.4.

/// Je Namensraum die Typen und dazu die Namen der Eigenschaften.
const PROPERTIES: [(&str, &[(&str, &str)]); 14] = [
    ("http://www.aiim.org/pdfa/ns/id/", &[("integer", "part"), ("text", "conformance amd corr")]),
    (
        "http://purl.org/dc/elements/1.1/",
        &[
            ("bag propername", "contributor publisher"),
            ("text", "coverage identifier source"),
            ("seq propername", "creator"),
            ("seq date", "date"),
            ("lang alt", "description rights title"),
            ("mimetype", "format"),
            ("bag locale", "language"),
            ("bag text", "relation subject type"),
        ],
    ),
    (
        "http://ns.adobe.com/xap/1.0/",
        &[
            ("bag text", "Advisory Identifier"),
            ("url", "BaseURL"),
            ("date", "CreateDate MetadataDate ModifyDate"),
            ("agentname", "CreatorTool"),
            ("text", "Label Nickname"),
            ("real", "Rating"),
            ("alt thumbnail", "Thumbnails"),
        ],
    ),
    (
        "http://ns.adobe.com/xap/1.0/rights/",
        &[
            ("url", "Certificate WebStatement"),
            ("boolean", "Marked"),
            ("bag propername", "Owner"),
            ("lang alt", "UsageTerms"),
        ],
    ),
    (
        "http://ns.adobe.com/xap/1.0/mm/",
        &[
            ("resourceref", "DerivedFrom ManagedFrom RenditionOf"),
            ("uri", "DocumentID InstanceID ManageTo ManageUI"),
            ("seq resourceevent", "History"),
            ("agentname", "Manager"),
            ("text", "ManagerVariant RenditionParams VersionID"),
            ("renditionclass", "RenditionClass"),
            ("seq version", "Versions"),
            ("url", "LastURL"),
            ("integer", "SaveID"),
        ],
    ),
    ("http://ns.adobe.com/xap/1.0/bj/", &[("bag job", "JobRef")]),
    (
        "http://ns.adobe.com/xap/1.0/t/pg/",
        &[
            ("dimensions", "MaxPageSize"),
            ("integer", "NPages"),
            ("bag font", "Fonts"),
            ("seq colorant", "Colorants"),
            ("seq text", "PlateNames"),
        ],
    ),
    (
        "http://ns.adobe.com/xmp/1.0/DynamicMedia/",
        &[
            ("projectlink", "projectRef"),
            (
                "text",
                "videoFrameRate videoPixelDepth videoColorSpace videoAlphaMode videoCompressor videoFieldOrder \
                 pullDown audioSampleType audioChannelType audioCompressor speakerPlacement tapeName altTapeName \
                 scene shotName shotLocation logComment artist album genre copyright composer engineer instrument key \
                 stretchMode timeSignature scaleType",
            ),
            ("dimensions", "videoFrameSize"),
            ("rational", "videoPixelAspectRatio fileDataRate"),
            ("colorant", "videoAlphaPremultipleColor"),
            ("boolean", "videoAlphaUnityIsTransparent loop"),
            ("integer", "audioSampleRate trackNumber"),
            ("timecode", "startTimecode altTimecode"),
            ("time", "duration introTime outCue relativeTimestamp"),
            ("date", "shotDate videoModDate audioModDate metadataModDate releaseDate"),
            ("seq marker", "markers"),
            ("bag media", "contributedMedia"),
            ("uri", "absPeakAudioFilePath relativePeakAudioFilePath"),
            ("real", "tempo numberOfBeats"),
            ("timescalestretch", "timeScaleParams"),
            ("resamplestretch", "resampleParams"),
            ("beatsplicestretch", "beatSpliceParams"),
        ],
    ),
    ("http://ns.adobe.com/pdf/1.3/", &[("text", "Keywords PDFVersion"), ("agentname", "Producer")]),
    (
        "http://ns.adobe.com/photoshop/1.0/",
        &[
            (
                "text",
                "AuthorsPosition Category City Country Credit Headline Instructions Source State \
                 TransmissionReference",
            ),
            ("propername", "CaptionWriter"),
            ("date", "DateCreated"),
            ("bag text", "SupplementalCategories"),
            ("integer", "Urgency"),
        ],
    ),
    (
        "http://ns.adobe.com/camera-raw-settings/1.0/",
        &[
            ("boolean", "AutoBrightness AutoContrast AutoExposure AutoShadows HasCrop HasSettings"),
            (
                "integer",
                "BlueHue BlueSaturation Brightness ChromaticAberrationB ChromaticAberrationR ColorNoiseReduction \
                 Contrast CropUnits GreenHue GreenSaturation LuminanceSmoothing RedHue RedSaturation Saturation \
                 ShadowTint Shadows Sharpness Temperature Tint VignetteAmount VignetteMidpoint",
            ),
            ("text", "CameraProfile RawFileName ToneCurveName Version WhiteBalance"),
            ("real", "CropAngle CropBottom CropHeight CropLeft CropRight CropTop CropWidth Exposure"),
            ("seq text", "ToneCurve"),
        ],
    ),
    (
        "http://ns.adobe.com/tiff/1.0/",
        &[
            ("lang alt", "Copyright ImageDescription"),
            (
                "integer",
                "ImageWidth ImageLength Compression PhotometricInterpretation Orientation SamplesPerPixel \
                 PlanarConfiguration YCbCrPositioning ResolutionUnit",
            ),
            ("seq integer", "BitsPerSample YCbCrSubSampling TransferFunction"),
            ("rational", "XResolution YResolution"),
            ("seq rational", "WhitePoint PrimaryChromaticities YCbCrCoefficients ReferenceBlackWhite"),
            ("date", "DateTime"),
            ("propername", "Make Model Artist"),
            ("agentname", "Software"),
        ],
    ),
    (
        "http://ns.adobe.com/exif/1.0/",
        &[
            (
                "integer",
                "Contrast Saturation Sharpness WhiteBalance ColorSpace PixelXDimension PixelYDimension \
                 ExposureProgram MeteringMode LightSource FocalPlaneResolutionUnit SensingMethod FileSource SceneType \
                 CustomRendered ExposureMode FocalLengthIn35mmFilm SceneCaptureType GainControl SubjectDistanceRange \
                 GPSAltitudeRef GPSDifferential",
            ),
            (
                "text",
                "ExifVersion FlashpixVersion RelatedSoundFile SpectralSensitivity ImageUniqueID GPSVersionID \
                 GPSSatellites GPSStatus GPSMeasureMode GPSSpeedRef GPSTrackRef GPSImgDirectionRef GPSMapDatum \
                 GPSDestBearingRef GPSDestDistanceRef GPSProcessingMethod GPSAreaInformation",
            ),
            ("seq integer", "ComponentsConfiguration ISOSpeedRatings SubjectArea SubjectLocation"),
            (
                "rational",
                "CompressedBitsPerPixel ExposureTime FNumber ShutterSpeedValue ApertureValue BrightnessValue \
                 ExposureBiasValue MaxApertureValue SubjectDistance FocalLength FlashEnergy FocalPlaneXResolution \
                 FocalPlaneYResolution ExposureIndex DigitalZoomRatio GPSAltitude GPSDOP GPSSpeed GPSTrack \
                 GPSImgDirection GPSDestBearing GPSDestDistance",
            ),
            ("lang alt", "UserComment"),
            ("date", "DateTimeOriginal DateTimeDigitized GPSTimeStamp"),
            ("oecf/sfr", "OECF SpatialFrequencyResponse"),
            ("flash", "Flash"),
            ("cfapattern", "CFAPattern"),
            ("devicesettings", "DeviceSettingDescription"),
            ("gpscoordinate", "GPSLatitude GPSLongitude GPSDestLatitude GPSDestLongitude"),
        ],
    ),
    ("http://ns.adobe.com/exif/1.0/aux/", &[("text", "Lens SerialNumber")]),
];

/// Typ einer Eigenschaft.
pub fn predefined(ns: &str, name: &str) -> Option<&'static str> {
    let (_, types) = PROPERTIES.iter().find(|(space, _)| *space == ns)?;
    types.iter().find(|(_, names)| names.split_ascii_whitespace().any(|n| n == name)).map(|(kind, _)| *kind)
}

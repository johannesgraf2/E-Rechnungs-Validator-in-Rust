//! Namen der Zeichen: Kodierungen nach ISO 32000-1, Anhang D, die festen Listen der Schriftformate und die
//! Adobe Glyph List.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Je Code der Name des Zeichens; leer, wo keines steht.
pub type Encoding = [&'static str; 256];

pub static STANDARD: LazyLock<Encoding> = LazyLock::new(|| column::<4>(LATIN, 1));

pub static MAC_ROMAN: LazyLock<Encoding> = LazyLock::new(|| {
    let mut encoding = column::<4>(LATIN, 2);
    encoding[0xCA] = "space";
    encoding
});

/// Codes ohne eigenes Zeichen stehen hier für den Aufzählungspunkt.
pub static WIN_ANSI: LazyLock<Encoding> = LazyLock::new(|| {
    let mut encoding = column::<4>(LATIN, 3);
    encoding[0xA0] = "space";
    encoding[0xAD] = "hyphen";
    encoding.iter_mut().skip(0x21).filter(|name| name.is_empty()).for_each(|name| *name = "bullet");
    encoding
});

/// Kapitälchen, Mediävalziffern und Ähnliches.
pub static MAC_EXPERT: LazyLock<Encoding> = LazyLock::new(|| column::<3>(EXPERT_SET, 1));

/// Dieselben Zeichen in der Kodierung, die CFF-Schriften dafür haben.
pub static EXPERT: LazyLock<Encoding> = LazyLock::new(|| column::<3>(EXPERT_SET, 2));

/// Zeichen, die Mac OS zusätzlich zu [`MAC_ROMAN`] kennt (ISO 32000-1, 9.6.6.4).
pub static MAC_OS: LazyLock<Vec<(&str, u8)>> = LazyLock::new(|| {
    let words: Vec<&str> = MAC_OS_CODES.split_whitespace().collect();
    words.as_chunks::<2>().0.iter().map(|[name, code]| (*name, hex(code))).collect()
});

/// Namen, die in jeder CFF-Schrift dieselbe Nummer haben (Adobe Technical Note 5176, Anhang A).
pub static CFF_STRINGS: LazyLock<Vec<&str>> = LazyLock::new(|| CFF_NAMES.split_whitespace().collect());

/// Zeichen in der Reihenfolge, auf die sich die Tabelle `post` in TrueType-Schriften bezieht.
pub static MACINTOSH: LazyLock<Vec<&str>> = LazyLock::new(|| MACINTOSH_NAMES.split_whitespace().collect());

/// Kodierung aus einer Tabelle, in deren Zeilen erst der Name und dann je Kodierung der Code steht.
fn column<const WIDTH: usize>(table: &'static str, column: usize) -> Encoding {
    let mut encoding = [""; 256];
    let words: Vec<&str> = table.split_whitespace().collect();
    for row in words.as_chunks::<WIDTH>().0.iter().filter(|row| row[column] != "-") {
        encoding[usize::from(hex(row[column]))] = row[0];
    }
    encoding
}

fn hex(digits: &str) -> u8 {
    u8::from_str_radix(digits, 16).unwrap_or_default()
}

/// Welcher Text zu einem Zeichennamen gehört (Adobe Glyph List).
#[derive(Default)]
pub struct GlyphList(HashMap<String, String>);

impl GlyphList {
    /// Liest eine Liste mit Zeilen wie `Aacute 00C1`.
    pub fn read(list: &str) -> GlyphList {
        let line = |line: &str| {
            let (name, codes) = line.split_once(' ')?;
            let codes = codes.split_whitespace().map(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?));
            Some((name.to_string(), codes.collect::<Option<String>>()?))
        };
        GlyphList(list.lines().filter_map(line).collect())
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}

/// Lateinische Zeichen mit ihren Codes in StandardEncoding, MacRomanEncoding und WinAnsiEncoding
/// (ISO 32000-1, D.2).
const LATIN: &str = "
A 41 41 41 a 61 61 61 Aacute - E7 C1 aacute - 87 E1 Acircumflex - E5 C2 acircumflex - 89 E2 acute C2 AB B4
Adieresis - 80 C4 adieresis - 8A E4 AE E1 AE C6 ae F1 BE E6 Agrave - CB C0 agrave - 88 E0 ampersand 26 26 26
Aring - 81 C5 aring - 8C E5 asciicircum 5E 5E 5E asciitilde 7E 7E 7E asterisk 2A 2A 2A at 40 40 40 Atilde - CC C3
atilde - 8B E3 B 42 42 42 b 62 62 62 backslash 5C 5C 5C bar 7C 7C 7C braceleft 7B 7B 7B braceright 7D 7D 7D
bracketleft 5B 5B 5B bracketright 5D 5D 5D breve C6 F9 - brokenbar - - A6 bullet B7 A5 95 C 43 43 43 c 63 63 63
caron CF FF - Ccedilla - 82 C7 ccedilla - 8D E7 cedilla CB FC B8 cent A2 A2 A2 circumflex C3 F6 88 colon 3A 3A 3A
comma 2C 2C 2C copyright - A9 A9 currency A8 DB A4 D 44 44 44 d 64 64 64 dagger B2 A0 86 daggerdbl B3 E0 87
degree - A1 B0 dieresis C8 AC A8 divide - D6 F7 dollar 24 24 24 dotaccent C7 FA - dotlessi F5 F5 - E 45 45 45
e 65 65 65 Eacute - 83 C9 eacute - 8E E9 Ecircumflex - E6 CA ecircumflex - 90 EA Edieresis - E8 CB edieresis - 91 EB
Egrave - E9 C8 egrave - 8F E8 eight 38 38 38 ellipsis BC C9 85 emdash D0 D1 97 endash B1 D0 96 equal 3D 3D 3D
Eth - - D0 eth - - F0 Euro - - 80 exclam 21 21 21 exclamdown A1 C1 A1 F 46 46 46 f 66 66 66 fi AE DE - five 35 35 35
fl AF DF - florin A6 C4 83 four 34 34 34 fraction A4 DA - G 47 47 47 g 67 67 67 germandbls FB A7 DF grave C1 60 60
greater 3E 3E 3E guillemotleft AB C7 AB guillemotright BB C8 BB guilsinglleft AC DC 8B guilsinglright AD DD 9B
H 48 48 48 h 68 68 68 hungarumlaut CD FD - hyphen 2D 2D 2D I 49 49 49 i 69 69 69 Iacute - EA CD iacute - 92 ED
Icircumflex - EB CE icircumflex - 94 EE Idieresis - EC CF idieresis - 95 EF Igrave - ED CC igrave - 93 EC J 4A 4A 4A
j 6A 6A 6A K 4B 4B 4B k 6B 6B 6B L 4C 4C 4C l 6C 6C 6C less 3C 3C 3C logicalnot - C2 AC Lslash E8 - - lslash F8 - -
M 4D 4D 4D m 6D 6D 6D macron C5 F8 AF mu - B5 B5 multiply - - D7 N 4E 4E 4E n 6E 6E 6E nine 39 39 39 Ntilde - 84 D1
ntilde - 96 F1 numbersign 23 23 23 O 4F 4F 4F o 6F 6F 6F Oacute - EE D3 oacute - 97 F3 Ocircumflex - EF D4
ocircumflex - 99 F4 Odieresis - 85 D6 odieresis - 9A F6 OE EA CE 8C oe FA CF 9C ogonek CE FE - Ograve - F1 D2
ograve - 98 F2 one 31 31 31 onehalf - - BD onequarter - - BC onesuperior - - B9 ordfeminine E3 BB AA
ordmasculine EB BC BA Oslash E9 AF D8 oslash F9 BF F8 Otilde - CD D5 otilde - 9B F5 P 50 50 50 p 70 70 70
paragraph B6 A6 B6 parenleft 28 28 28 parenright 29 29 29 percent 25 25 25 period 2E 2E 2E periodcentered B4 E1 B7
perthousand BD E4 89 plus 2B 2B 2B plusminus - B1 B1 Q 51 51 51 q 71 71 71 question 3F 3F 3F questiondown BF C0 BF
quotedbl 22 22 22 quotedblbase B9 E3 84 quotedblleft AA D2 93 quotedblright BA D3 94 quoteleft 60 D4 91
quoteright 27 D5 92 quotesinglbase B8 E2 82 quotesingle A9 27 27 R 52 52 52 r 72 72 72 registered - A8 AE
ring CA FB - S 53 53 53 s 73 73 73 Scaron - - 8A scaron - - 9A section A7 A4 A7 semicolon 3B 3B 3B seven 37 37 37
six 36 36 36 slash 2F 2F 2F space 20 20 20 sterling A3 A3 A3 T 54 54 54 t 74 74 74 Thorn - - DE thorn - - FE
three 33 33 33 threequarters - - BE threesuperior - - B3 tilde C4 F7 98 trademark - AA 99 two 32 32 32
twosuperior - - B2 U 55 55 55 u 75 75 75 Uacute - F2 DA uacute - 9C FA Ucircumflex - F3 DB ucircumflex - 9E FB
Udieresis - 86 DC udieresis - 9F FC Ugrave - F4 D9 ugrave - 9D F9 underscore 5F 5F 5F V 56 56 56 v 76 76 76
W 57 57 57 w 77 77 77 X 58 58 58 x 78 78 78 Y 59 59 59 y 79 79 79 Yacute - - DD yacute - - FD Ydieresis - D9 9F
ydieresis - D8 FF yen A5 B4 A5 Z 5A 5A 5A z 7A 7A 7A Zcaron - - 8E zcaron - - 9E zero 30 30 30
";

/// Zeichen für gehobenen Satz mit ihren Codes in MacExpertEncoding (ISO 32000-1, D.4) und in der Kodierung
/// Expert (Adobe Technical Note 5176, Anhang B).
const EXPERT_SET: &str = "
Aacutesmall 87 E1 Acircumflexsmall 89 E2 Acutesmall 27 27 Adieresissmall 8A E4 AEsmall BE E6 Agravesmall 88 E0
ampersandsmall 26 26 Aringsmall 8C E5 Asmall 61 61 asuperior 81 41 Atildesmall 8B E3 Brevesmall F3 A9 Bsmall 62 62
bsuperior F5 42 Caronsmall AE AA Ccedillasmall 8D E7 Cedillasmall C9 B8 centinferior A9 DC centoldstyle 23 A2
centsuperior 82 43 Circumflexsmall 5E 5E colon 3A 3A colonmonetary 7B 7B comma 2C 2C commainferior B2 DF commasuperior
F8 3C Csmall 63 63 Dieresissmall AC A8 dollarinferior B6 DD dollaroldstyle 24 24 dollarsuperior 25 25 Dotaccentsmall
FA AC Dsmall 64 64 dsuperior EB 44 Eacutesmall 8E E9 Ecircumflexsmall 90 EA Edieresissmall 91 EB Egravesmall 8F E8
eightinferior A5 DA eightoldstyle 38 38 eightsuperior A1 D0 Esmall 65 65 esuperior E4 45 Ethsmall 44 F0
exclamdownsmall D6 A1 exclamsmall 21 21 ff 56 56 ffi 59 59 ffl 5A 5A fi 57 57 figuredash D0 B2 fiveeighths 4C C2
fiveinferior B0 D7 fiveoldstyle 35 35 fivesuperior DE CD fl 58 58 fourinferior A2 D6 fouroldstyle 34 34 foursuperior
DD CC fraction 2F 2F Fsmall 66 66 Gravesmall 60 60 Gsmall 67 67 Hsmall 68 68 Hungarumlautsmall 22 22 hyphen 2D 2D
hypheninferior 5F B3 hyphensuperior D1 5F Iacutesmall 92 ED Icircumflexsmall 94 EE Idieresissmall 95 EF Igravesmall 93
EC Ismall 69 69 isuperior E9 49 Jsmall 6A 6A Ksmall 6B 6B Lslashsmall C2 A3 Lsmall 6C 6C lsuperior F1 4C Macronsmall
F4 AF Msmall 6D 6D msuperior F7 4D nineinferior BB DB nineoldstyle 39 39 ninesuperior E1 D1 Nsmall 6E 6E nsuperior F6
4E Ntildesmall 96 F1 Oacutesmall 97 F3 Ocircumflexsmall 99 F4 Odieresissmall 9A F6 OEsmall CF F7 Ogoneksmall F2 B6
Ogravesmall 98 F2 onedotenleader 2B 2B oneeighth 4A C0 onefitted 7C 7C onehalf 48 BD oneinferior C1 D3 oneoldstyle 31
31 onequarter 47 BC onesuperior DA C9 onethird 4E C4 Oslashsmall BF F8 Osmall 6F 6F osuperior AF 4F Otildesmall 9B F5
parenleftinferior 5B 5B parenleftsuperior 28 28 parenrightinferior 5D 5D parenrightsuperior 29 29 period 2E 2E
periodinferior B3 DE periodsuperior F9 3E Psmall 70 70 Qsmall 71 71 questiondownsmall C0 BF questionsmall 3F 3F
Ringsmall FB B7 Rsmall 72 72 rsuperior E5 52 rupiah 7D 7D Scaronsmall A7 A6 semicolon 3B 3B seveneighths 4D C3
seveninferior A6 D9 sevenoldstyle 37 37 sevensuperior E0 CF sixinferior A4 D8 sixoldstyle 36 36 sixsuperior DF CE
space 20 20 Ssmall 73 73 ssuperior EA 53 Thornsmall B9 FE threeeighths 4B C1 threeinferior A3 D5 threeoldstyle 33 33
threequarters 49 BE threequartersemdash 3D 3D threesuperior DC CB Tildesmall 7E 7E Tsmall 74 74 tsuperior E6 54
twodotenleader 2A 2A twoinferior AA D4 twooldstyle 32 32 twosuperior DB CA twothirds 4F C5 Uacutesmall 9C FA
Ucircumflexsmall 9E FB Udieresissmall 9F FC Ugravesmall 9D F9 Usmall 75 75 Vsmall 76 76 Wsmall 77 77 Xsmall 78 78
Yacutesmall B4 FD Ydieresissmall D8 FF Ysmall 79 79 Zcaronsmall BD A7 zeroinferior BC D2 zerooldstyle 30 30
zerosuperior E2 C8 Zsmall 7A 7A
";

const MAC_OS_CODES: &str = "
notequal AD infinity B0 lessequal B2 greaterequal B3 partialdiff B6 summation B7 product B8 pi B9 integral BA
Omega BD radical C3 approxequal C5 Delta C6 lozenge D7 apple F0
";

const CFF_NAMES: &str = "
.notdef space exclam quotedbl numbersign dollar percent ampersand quoteright parenleft parenright asterisk plus
comma hyphen period slash zero one two three four five six seven eight nine colon semicolon less equal greater
question at A B C D E F G H I J K L M N O P Q R S T U V W X Y Z bracketleft backslash bracketright asciicircum
underscore quoteleft a b c d e f g h i j k l m n o p q r s t u v w x y z braceleft bar braceright asciitilde
exclamdown cent sterling fraction yen florin section currency quotesingle quotedblleft guillemotleft guilsinglleft
guilsinglright fi fl endash dagger daggerdbl periodcentered paragraph bullet quotesinglbase quotedblbase
quotedblright guillemotright ellipsis perthousand questiondown grave acute circumflex tilde macron breve dotaccent
dieresis ring cedilla hungarumlaut ogonek caron emdash AE ordfeminine Lslash Oslash OE ordmasculine ae dotlessi
lslash oslash oe germandbls onesuperior logicalnot mu trademark Eth onehalf plusminus Thorn onequarter divide
brokenbar degree thorn threequarters twosuperior registered minus eth multiply threesuperior copyright Aacute
Acircumflex Adieresis Agrave Aring Atilde Ccedilla Eacute Ecircumflex Edieresis Egrave Iacute Icircumflex Idieresis
Igrave Ntilde Oacute Ocircumflex Odieresis Ograve Otilde Scaron Uacute Ucircumflex Udieresis Ugrave Yacute Ydieresis
Zcaron aacute acircumflex adieresis agrave aring atilde ccedilla eacute ecircumflex edieresis egrave iacute
icircumflex idieresis igrave ntilde oacute ocircumflex odieresis ograve otilde scaron uacute ucircumflex udieresis
ugrave yacute ydieresis zcaron exclamsmall Hungarumlautsmall dollaroldstyle dollarsuperior ampersandsmall Acutesmall
parenleftsuperior parenrightsuperior twodotenleader onedotenleader zerooldstyle oneoldstyle twooldstyle
threeoldstyle fouroldstyle fiveoldstyle sixoldstyle sevenoldstyle eightoldstyle nineoldstyle commasuperior
threequartersemdash periodsuperior questionsmall asuperior bsuperior centsuperior dsuperior esuperior isuperior
lsuperior msuperior nsuperior osuperior rsuperior ssuperior tsuperior ff ffi ffl parenleftinferior
parenrightinferior Circumflexsmall hyphensuperior Gravesmall Asmall Bsmall Csmall Dsmall Esmall Fsmall Gsmall Hsmall
Ismall Jsmall Ksmall Lsmall Msmall Nsmall Osmall Psmall Qsmall Rsmall Ssmall Tsmall Usmall Vsmall Wsmall Xsmall
Ysmall Zsmall colonmonetary onefitted rupiah Tildesmall exclamdownsmall centoldstyle Lslashsmall Scaronsmall
Zcaronsmall Dieresissmall Brevesmall Caronsmall Dotaccentsmall Macronsmall figuredash hypheninferior Ogoneksmall
Ringsmall Cedillasmall questiondownsmall oneeighth threeeighths fiveeighths seveneighths onethird twothirds
zerosuperior foursuperior fivesuperior sixsuperior sevensuperior eightsuperior ninesuperior zeroinferior oneinferior
twoinferior threeinferior fourinferior fiveinferior sixinferior seveninferior eightinferior nineinferior
centinferior dollarinferior periodinferior commainferior Agravesmall Aacutesmall Acircumflexsmall Atildesmall
Adieresissmall Aringsmall AEsmall Ccedillasmall Egravesmall Eacutesmall Ecircumflexsmall Edieresissmall Igravesmall
Iacutesmall Icircumflexsmall Idieresissmall Ethsmall Ntildesmall Ogravesmall Oacutesmall Ocircumflexsmall
Otildesmall Odieresissmall OEsmall Oslashsmall Ugravesmall Uacutesmall Ucircumflexsmall Udieresissmall Yacutesmall
Thornsmall Ydieresissmall 001.000 001.001 001.002 001.003 Black Bold Book Light Medium Regular Roman Semibold
";

const MACINTOSH_NAMES: &str = "
.notdef .null nonmarkingreturn space exclam quotedbl numbersign dollar percent ampersand quotesingle parenleft
parenright asterisk plus comma hyphen period slash zero one two three four five six seven eight nine colon semicolon
less equal greater question at A B C D E F G H I J K L M N O P Q R S T U V W X Y Z bracketleft backslash
bracketright asciicircum underscore grave a b c d e f g h i j k l m n o p q r s t u v w x y z braceleft bar
braceright asciitilde Adieresis Aring Ccedilla Eacute Ntilde Odieresis Udieresis aacute agrave acircumflex adieresis
atilde aring ccedilla eacute egrave ecircumflex edieresis iacute igrave icircumflex idieresis ntilde oacute ograve
ocircumflex odieresis otilde uacute ugrave ucircumflex udieresis dagger degree cent sterling section bullet
paragraph germandbls registered copyright trademark acute dieresis notequal AE Oslash infinity plusminus lessequal
greaterequal yen mu partialdiff summation product pi integral ordfeminine ordmasculine Omega ae oslash questiondown
exclamdown logicalnot radical florin approxequal Delta guillemotleft guillemotright ellipsis nonbreakingspace Agrave
Atilde Otilde OE oe endash emdash quotedblleft quotedblright quoteleft quoteright divide lozenge ydieresis Ydieresis
fraction currency guilsinglleft guilsinglright fi fl daggerdbl periodcentered quotesinglbase quotedblbase
perthousand Acircumflex Ecircumflex Aacute Edieresis Egrave Iacute Icircumflex Idieresis Igrave Oacute Ocircumflex
apple Ograve Uacute Ucircumflex Ugrave dotlessi circumflex tilde macron breve dotaccent ring cedilla hungarumlaut
ogonek caron Lslash lslash Scaron scaron Zcaron zcaron brokenbar Eth eth Yacute yacute Thorn thorn minus multiply
onesuperior twosuperior threesuperior onehalf onequarter threequarters franc Gbreve gbreve Idotaccent Scedilla
scedilla Cacute cacute Ccaron ccaron dcroat
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kodierungen_nach_der_norm() {
        assert_eq!((STANDARD[0x27], STANDARD[0x60], STANDARD[0xE1]), ("quoteright", "quoteleft", "AE"));
        assert_eq!((MAC_ROMAN[0x8A], MAC_ROMAN[0xCA], MAC_ROMAN[0xAD]), ("adieresis", "space", ""));
        assert_eq!((WIN_ANSI[0x80], WIN_ANSI[0xE4], WIN_ANSI[0x81]), ("Euro", "adieresis", "bullet"));
        assert_eq!((WIN_ANSI[0x1F], WIN_ANSI[0x20], WIN_ANSI[0x7F]), ("", "space", "bullet"));
        assert_eq!(
            (MAC_EXPERT[0x57], MAC_EXPERT[0xBE], EXPERT[0x57], EXPERT[0xE6]),
            ("fi", "AEsmall", "fi", "AEsmall")
        );
        let count = |encoding: &Encoding| encoding.iter().filter(|name| !name.is_empty()).count();
        assert_eq!((count(&STANDARD), count(&MAC_EXPERT), count(&EXPERT)), (149, 165, 165));
    }

    #[test]
    fn feste_listen() {
        assert_eq!((CFF_STRINGS.len(), CFF_STRINGS[1], CFF_STRINGS[390]), (391, "space", "Semibold"));
        assert_eq!((MACINTOSH.len(), MACINTOSH[3], MACINTOSH[257]), (258, "space", "dcroat"));
        assert!(MAC_OS.contains(&("notequal", 0xAD)) && MAC_OS.len() == 15);
    }

    #[test]
    fn liste_der_texte() {
        let list = GlyphList::read("A 0041\ndalethatafpatah 05D3 05B2\n");
        assert_eq!((list.text("A"), list.text("dalethatafpatah")), (Some("A"), Some("\u{5d3}\u{5b2}")));
        assert_eq!(list.text("fehlt"), None);
    }
}

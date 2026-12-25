//! Rechnung im PDF, an der alles stimmt, und Teile davon.

use super::Pdf;

pub const CATALOG: &str = "<</Type /Catalog /Pages 2 0 R /Metadata 4 0 R /AF [5 0 R] \
                       /Names <</EmbeddedFiles <</Names [(factur-x.xml) 5 0 R]>>>>>>";
pub const METADATA: &str = "<?xpacket begin='' id='W5M0MpCehiHzreSzNTczkc9d'?>
<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
  <rdf:Description rdf:about='' xmlns:pdfaid='http://www.aiim.org/pdfa/ns/id/' pdfaid:part='3' pdfaid:conformance='B'/>
  <rdf:Description rdf:about='' xmlns:fx='urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#'>
    <fx:ConformanceLevel>EXTENDED</fx:ConformanceLevel>
    <fx:DocumentType>INVOICE</fx:DocumentType>
    <fx:DocumentFileName>factur-x.xml</fx:DocumentFileName>
    <fx:Version>1.0</fx:Version>
  </rdf:Description>
</rdf:RDF>
<?xpacket end='w'?>";

pub fn metadata(pdf: Pdf, xmp: &str) -> Pdf {
    pdf.stream(4, "/Type /Metadata /Subtype /XML", xmp.as_bytes())
}

/// Bettet eine Datei ein: das Objekt mit dieser Nummer und das danach.
pub fn attach(pdf: Pdf, number: u32, name: &str, data: &[u8]) -> Pdf {
    let embedded = number + 1;
    let entries = format!("/Type /Filespec /F ({name}) /UF ({name}) /AFRelationship /Data /EF <</F {embedded} 0 R>>");
    pdf.object(number, &format!("<<{entries}>>")).stream(embedded, "/Type /EmbeddedFile /Subtype /text#2Fxml", data)
}

/// Eine Rechnung, an der alles stimmt.
pub fn good() -> Pdf {
    let xml = std::fs::read("tests/mustang/gruppen.xml").unwrap();
    metadata(attach(Pdf::new().object(1, CATALOG), 5, "factur-x.xml", &xml), METADATA)
}

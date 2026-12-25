import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.stream.IntStream;
import javax.xml.transform.stream.StreamSource;
import net.sf.saxon.s9api.Axis;
import net.sf.saxon.s9api.Processor;
import net.sf.saxon.s9api.QName;
import net.sf.saxon.s9api.SaxonApiException;
import net.sf.saxon.s9api.XdmDestination;
import net.sf.saxon.s9api.XdmNode;
import net.sf.saxon.s9api.XdmNodeKind;
import net.sf.saxon.s9api.XsltExecutable;
import net.sf.saxon.s9api.XsltTransformer;

/**
 * Wendet eine kompilierte Schematron-Datei mit Saxon auf viele Rechnungen an, je Rechnung eine Zeile.
 *
 * <p>Das Gegenstück in Rust ist {@code examples/abgleich.rs}; beide schreiben dasselbe Format. Aufruf
 * siehe README.md in diesem Ordner.
 */
public class Regeln {
    private static final String SVRL = "{http://purl.oclc.org/dsdl/svrl}";

    public static void main(String[] args) throws Exception {
        Processor processor = new Processor(false);
        XsltExecutable rules = processor.newXsltCompiler().compile(new StreamSource(new File(args[0])));
        List<String> files = Files.readAllLines(Path.of(args[1]));
        List<String> lines = IntStream.range(0, files.size())
                .parallel()
                .mapToObj(i -> files.get(i) + "\t" + check(processor, rules, files.get(i)))
                .toList();
        Files.writeString(Path.of(args[2]), String.join("\n", lines) + "\n");
    }

    private static String check(Processor processor, XsltExecutable rules, String file) {
        XdmNode invoice;
        try {
            invoice = processor.newDocumentBuilder().build(new StreamSource(new File(file)));
        } catch (SaxonApiException e) {
            return "XML-FEHLER";
        }
        try {
            XsltTransformer transformer = rules.load();
            transformer.setErrorListener(new Silent());
            transformer.setInitialContextNode(invoice);
            XdmDestination report = new XdmDestination();
            transformer.setDestination(report);
            transformer.transform();
            return show(report.getXdmNode());
        } catch (SaxonApiException e) {
            String code = e.getErrorCode() == null ? "" : e.getErrorCode().getLocalName();
            return "FEHLER " + code + " " + escape(e.getMessage());
        }
    }

    private static String show(XdmNode report) {
        int fired = 0;
        StringBuilder findings = new StringBuilder();
        for (XdmNode node : (Iterable<XdmNode>) () -> report.axisIterator(Axis.DESCENDANT)) {
            if (node.getNodeKind() != XdmNodeKind.ELEMENT || !node.getNodeName().getClarkName().startsWith(SVRL)) {
                continue;
            }
            String name = node.getNodeName().getLocalName();
            if (name.equals("fired-rule")) {
                fired++;
            } else if (name.equals("failed-assert") || name.equals("successful-report")) {
                String text = "";
                for (XdmNode child : node.children("text")) {
                    text = child.getStringValue();
                }
                findings.append('\t').append(name.equals("failed-assert") ? "" : "REPORT ")
                        .append(attribute(node, "id")).append('|')
                        .append(attribute(node, "flag")).append('|')
                        .append(attribute(node, "location")).append('|')
                        .append(escape(text));
            }
        }
        return "regeln=" + fired + findings;
    }

    private static String attribute(XdmNode node, String name) {
        String value = node.getAttributeValue(new QName(name));
        return value == null ? "" : escape(value);
    }

    private static String escape(String text) {
        return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r");
    }

    private static final class Silent implements javax.xml.transform.ErrorListener {
        @Override
        public void warning(javax.xml.transform.TransformerException e) {}

        @Override
        public void error(javax.xml.transform.TransformerException e) {}

        @Override
        public void fatalError(javax.xml.transform.TransformerException e) {}
    }
}

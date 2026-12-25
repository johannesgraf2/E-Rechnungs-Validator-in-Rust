import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import javax.xml.transform.stream.StreamSource;
import net.sf.saxon.s9api.Processor;
import net.sf.saxon.s9api.SaxonApiException;
import net.sf.saxon.s9api.XPathCompiler;
import net.sf.saxon.s9api.XdmAtomicValue;
import net.sf.saxon.s9api.XdmItem;
import net.sf.saxon.s9api.XdmNode;

/**
 * Wertet XPath-Ausdrücke mit Saxon aus. Das Ergebnis ist die Solldatei für die Tests des Prüfkerns.
 *
 * <p>Aufruf siehe README.md in diesem Ordner.
 */
public class Ausdruecke {
    public static void main(String[] args) throws Exception {
        Processor processor = new Processor(false);
        XdmNode document = processor.newDocumentBuilder().build(new StreamSource(Path.of(args[0]).toFile()));
        XPathCompiler compiler = processor.newXPathCompiler();
        compiler.declareNamespace("p", "urn:p");
        compiler.declareNamespace("q", "urn:q");
        List<String> out = new ArrayList<>();
        for (String line : Files.readAllLines(Path.of(args[1]))) {
            if (line.isBlank() || line.startsWith("#")) {
                continue;
            }
            out.add(line + "\t" + evaluate(compiler, document, line));
        }
        Files.writeString(Path.of(args[2]), String.join("\n", out) + "\n");
    }

    private static String evaluate(XPathCompiler compiler, XdmNode document, String expression) {
        List<String> items = new ArrayList<>();
        try {
            for (XdmItem item : compiler.evaluate(expression, document)) {
                items.add(show(item));
            }
        } catch (SaxonApiException e) {
            return "FEHLER " + (e.getErrorCode() == null ? "?" : e.getErrorCode().getLocalName());
        }
        return items.isEmpty() ? "()" : String.join(" | ", items);
    }

    private static String show(XdmItem item) {
        String text = item.getStringValue().replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t");
        if (item instanceof XdmAtomicValue value) {
            return value.getTypeName().getLocalName() + " " + text;
        }
        XdmNode node = (XdmNode) item;
        String name = node.getNodeName() == null ? "" : node.getNodeName().toString();
        return node.getNodeKind().toString().toLowerCase() + "(" + name + ") " + text;
    }
}

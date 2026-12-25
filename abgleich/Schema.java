import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.stream.IntStream;
import javax.xml.XMLConstants;
import javax.xml.transform.stream.StreamSource;
import javax.xml.validation.SchemaFactory;
import javax.xml.validation.Validator;
import org.xml.sax.ErrorHandler;
import org.xml.sax.SAXException;
import org.xml.sax.SAXParseException;

/**
 * Prüft viele Dateien mit dem XML-Schema-Prüfer des JDK (Xerces), je Datei eine Zeile.
 *
 * <p>Das Gegenstück in Rust ist {@code examples/schema.rs}; beide schreiben dasselbe Format. Aufruf
 * siehe README.md in diesem Ordner.
 */
public class Schema {
    public static void main(String[] args) throws Exception {
        SchemaFactory factory = SchemaFactory.newInstance(XMLConstants.W3C_XML_SCHEMA_NS_URI);
        javax.xml.validation.Schema schema = factory.newSchema(new File(args[0]));
        List<String> files = Files.readAllLines(Path.of(args[1]));
        List<String> lines = IntStream.range(0, files.size())
                .parallel()
                .mapToObj(i -> files.get(i) + check(schema, files.get(i)))
                .toList();
        Files.writeString(Path.of(args[2]), String.join("\n", lines) + "\n");
    }

    private static String check(javax.xml.validation.Schema schema, String file) {
        Collector collector = new Collector();
        try {
            Validator validator = schema.newValidator();
            validator.setErrorHandler(collector);
            validator.validate(new StreamSource(new File(file)));
        } catch (SAXParseException e) {
            // Nach einem Fehler in der XML-Struktur bricht der Prüfer ab; gemeldet ist er schon.
        } catch (Exception e) {
            collector.text.append("\tAUSNAHME ").append(escape(e.toString()));
        }
        return collector.text.toString();
    }

    private static String escape(String text) {
        return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r");
    }

    private static final class Collector implements ErrorHandler {
        private final StringBuilder text = new StringBuilder();

        private void add(String kind, SAXParseException e) {
            text.append('\t').append(kind).append(e.getLineNumber()).append(':').append(e.getColumnNumber())
                    .append(' ').append(escape(e.getMessage()));
        }

        @Override
        public void warning(SAXParseException e) {
            add("WARNUNG ", e);
        }

        @Override
        public void error(SAXParseException e) {
            add("", e);
        }

        @Override
        public void fatalError(SAXParseException e) throws SAXException {
            add("XML ", e);
            throw e;
        }
    }
}

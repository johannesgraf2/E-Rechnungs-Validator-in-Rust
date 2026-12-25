// Gleiche Prüfung wie --action validate --no-notices, mit einer JVM für den ganzen Ordner.
import java.nio.file.Files;
import java.nio.file.Path;
import org.mustangproject.validator.ZUGFeRDValidator;

public class Mustang {
    public static void main(String[] args) throws Exception {
        Path output = Files.createDirectories(Path.of(args[1]));
        try (var files = Files.list(Path.of(args[0]))) {
            for (Path file : files.sorted().toList()) {
                String name = file.getFileName().toString();
                if (!name.endsWith(".xml") && !name.endsWith(".pdf")) continue;
                String stem = name.substring(0, name.length() - 4);
                var validator = new ZUGFeRDValidator();
                validator.disableNotices();
                String report;
                try {
                    report = validator.validate(file.toString());
                } catch (RuntimeException e) {
                    Files.writeString(output.resolve(stem + ".exception"), e.toString());
                    continue;
                }
                Files.writeString(output.resolve(stem + "-report.xml"), report);
            }
        }
    }
}

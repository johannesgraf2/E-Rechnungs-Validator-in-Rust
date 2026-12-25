import java.io.ByteArrayInputStream;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.logging.LogManager;
import org.verapdf.gf.foundry.VeraGreenfieldFoundryProvider;
import org.verapdf.pdfa.Foundries;
import org.verapdf.pdfa.PDFAParser;
import org.verapdf.pdfa.flavours.PDFAFlavour;
import org.verapdf.pdfa.validation.profiles.Profiles;
import org.verapdf.pdfa.validation.profiles.Rule;
import org.verapdf.pdfa.validation.profiles.RuleId;
import org.verapdf.pdfa.validation.profiles.ValidationProfile;
import org.verapdf.pdfa.validation.validators.BaseValidator;
import org.verapdf.pdfa.validation.validators.FlavourValidator;

/**
 * Zählt mit veraPDF, wie oft PDF-Dateien jede Regel eines Profils einhalten und verletzen.
 *
 * <p>Das Gegenstück in Rust ist {@code examples/pdfa.rs}; beide schreiben dasselbe Format. Aufruf
 * siehe README.md in diesem Ordner.
 */
public class Pdfa extends BaseValidator {
    /** Manche Dateien bringen veraPDF in eine Endlosschleife. */
    private static final int SECONDS = 60;

    private final Map<String, int[]> counts = new TreeMap<>();

    private Pdfa(ValidationProfile profile) {
        super(profile, 100, false, false, false);
    }

    /** Hier kommt jede einzelne Prüfung vorbei; veraPDF selbst hört bei zu vielen auf, sie zu zählen. */
    @Override
    protected void processAssertionResult(
            FlavourValidator validator,
            boolean passed,
            String place,
            Rule rule,
            org.verapdf.model.baselayer.Object object) {
        RuleId id = rule.getRuleId();
        counts.computeIfAbsent(id.getClause() + "-" + id.getTestNumber(), key -> new int[2])[passed ? 0 : 1]++;
        super.processAssertionResult(validator, passed, place, rule, object);
    }

    public static void main(String[] args) throws Exception {
        LogManager.getLogManager().reset();
        VeraGreenfieldFoundryProvider.initialise();
        String[] wanted = args.length > 2 ? Arrays.copyOfRange(args, 2, args.length) : new String[] {"3A", "3B", "3U"};
        try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(Path.of(args[1])))) {
            for (String file : Files.readAllLines(Path.of(args[0]))) {
                for (String profile : wanted) {
                    out.print(file + "\t" + profile.toLowerCase() + "\t" + limited(file, profile.toLowerCase()) + "\n");
                }
                out.flush();
            }
        }
        // Eine Prüfung, die nicht fertig wurde, läuft sonst weiter.
        System.exit(0);
    }

    /** Gibt der Prüfung einen eigenen Thread, damit sie sich aufgeben lässt. */
    private static String limited(String file, String profile) throws InterruptedException {
        var task = new FutureTask<>(() -> check(Files.readAllBytes(Path.of(file)), profile));
        var thread = new Thread(task);
        thread.setDaemon(true);
        thread.start();
        try {
            return task.get(SECONDS, TimeUnit.SECONDS);
        } catch (TimeoutException e) {
            return "FEHLER\tnach " + SECONDS + " Sekunden nicht fertig";
        } catch (ExecutionException e) {
            return "FEHLER\t" + String.valueOf(e.getCause()).replaceAll("\\s+", " ");
        }
    }

    private static String check(byte[] data, String name) throws Exception {
        try (PDFAParser parser =
                Foundries.defaultInstance().createParser(new ByteArrayInputStream(data), PDFAFlavour.byFlavourId(name))) {
            PDFAFlavour flavour = parser.getFlavour();
            var validator = new Pdfa(Profiles.getVeraProfileDirectory().getValidationProfileByFlavour(flavour));
            boolean compliant = validator.validate(parser).isCompliant();
            List<String> rules = new ArrayList<>();
            validator.counts.forEach((rule, count) -> rules.add(rule + "=" + count[0] + "/" + count[1]));
            rules.sort(null);
            return flavour.getId() + "\t" + compliant + "\t" + String.join(" ", rules);
        }
    }
}

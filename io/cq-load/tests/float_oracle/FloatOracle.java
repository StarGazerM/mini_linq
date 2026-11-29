// Regenerate with OpenJDK 21+: java FloatOracle.java > probes.tsv
// Cases 01-30 transcribe RangeScout-data/probes/float_builtins.{ql,csv}.
// CSV is a lossy toString observation (notably cases 10/11). Evaluate the same
// binary64 expression here, using Double.compare for QL's total order/equality,
// and record Double.doubleToLongBits (canonical quiet NaN) rather than reparsing
// the displayed decimal. Later cases exercise conversions and operation edges.
final class FloatOracle {
    static final double inf = Double.POSITIVE_INFINITY, nan = Double.NaN;
    static String bits(double x) { return "%016x".formatted(Double.doubleToRawLongBits(x)); }
    static void row(String id, String op, double a, double b, double c, long n) {
        long result = switch (op) {
            case "Maximum" -> Double.doubleToLongBits(Math.max(a, b));
            case "Minimum" -> Double.doubleToLongBits(Math.min(a, b));
            case "Add" -> Double.doubleToLongBits(a + b);
            case "SumGt" -> Double.compare(a + b, c) > 0 ? 1 : 0;
            case "NextDown" -> Double.doubleToLongBits(Math.nextDown(a));
            case "NextUp" -> Double.doubleToLongBits(Math.nextUp(a));
            case "SameNextUp" -> Double.compare(Math.nextUp(a), Math.nextUp(b)) == 0 ? 1 : 0;
            case "Floor" -> Double.doubleToLongBits(Math.floor(a));
            case "Ceil" -> Double.doubleToLongBits(Math.ceil(a));
            case "Pow2" -> Double.doubleToLongBits(Math.scalb(1.0, (int)Math.clamp(n, -1075, 1024)));
            case "PowGtZero" -> Math.scalb(1.0, (int)n) > 0.0 ? 1 : 0;
            case "Div" -> Double.doubleToLongBits(a / b);
            case "Rem" -> Double.doubleToLongBits(a % b);
            case "SameDiv" -> Double.compare(a, b / c) == 0 ? 1 : 0;
            case "Abs" -> Double.doubleToLongBits(Math.abs(a));
            case "PowTimesEq" -> Double.compare(Math.scalb(1.0, (int)n) * a, b) == 0 ? 1 : 0;
            case "ResidualGtZero" -> Double.compare((a + b) - c, 0.0) > 0 ? 1 : 0;
            case "Sub" -> Double.doubleToLongBits(a - b);
            case "Mul" -> Double.doubleToLongBits(a * b);
            case "MulThenAdd" -> Double.doubleToLongBits(a * b + c);
            case "ToLong" -> (long)a;
            case "FromLong" -> Double.doubleToLongBits((double)n);
            case "Neg" -> Double.doubleToLongBits(-a);
            case "FromBits" -> Double.doubleToLongBits(Double.longBitsToDouble(n));
            default -> throw new AssertionError(op);
        };
        emit(id, op, bits(a), b, c, n, result);
    }
    static void row(String id, String op, double a, double b) { row(id, op, a, b, 0, 0); }
    static void emit(String id, String op, String a, double b, double c, long n, long result) {
        System.out.printf("%s\t%s\t%s\t%s\t%s\t%d\t%016x%n", id, op, a, bits(b), bits(c), n, result);
    }
    static void text(String id, String input, boolean compare) {
        try {
            double a = Double.parseDouble(input);
            emit(id, compare ? "Equal" : "Value", ":" + input, 0.1, 0, 0,
                compare ? (Double.compare(a, 0.1) == 0 ? 1 : 0) : Double.doubleToLongBits(a));
        } catch (NumberFormatException e) {
            emit(id, "Invalid", ":" + input, 0, 0, 0, 0);
        }
    }
    public static void main(String[] args) {
        System.out.println("case\top\ta\tb\tc\tlong\texpected");
        row("01", "Maximum", -0., 0.); row("02", "Maximum", 0., -0.);
        row("03", "Minimum", -0., 0.); row("04", "Minimum", 0., -0.);
        row("05", "Maximum", nan, 1.); row("06", "Minimum", 1., nan);
        row("07", "Add", inf, -inf); row("08", "SumGt", inf, -inf, inf, 0);
        row("09", "Add", -0., 0.); row("10", "NextDown", 0., 0.);
        row("11", "NextUp", -0., 0.); row("12", "SameNextUp", -0., 0.);
        row("13", "NextUp", inf, 0.); row("14", "NextUp", 0x1p53, 0.);
        row("15", "Floor", -0., 0.); row("16", "Ceil", -0.5, 0.);
        row("17", "Floor", nan, 0.); row("18", "Pow2", 0., 0., 0., 63);
        row("19", "PowGtZero", 0., 0., 0., -1074); row("20", "Div", -7., 2.);
        row("21", "Div", 1., -0.); text("22", "4294967295", false);
        text("23", "0x10", false); text("24", "1e400", false); text("25", "0.1", true);
        row("26", "Rem", 2.5, -1.); row("27", "SameDiv", nan, 0., 0., 0);
        row("28", "Abs", -0., 0.); row("29", "PowTimesEq", 2., inf, 0., 1023);
        row("30", "ResidualGtZero", 0.1, 0.2, 0.3, 0);
        // (1 + 2^-27)(1 - 2^-27) rounds to 1; fusing the -1 gives -2^-54.
        row("contraction", "MulThenAdd", 1. + 0x1p-27, 1. - 0x1p-27, -1., 0);
        row("sub", "Sub", 1., 0x1p-53); row("mul_negative_zero", "Mul", -0., 2.);
        row("div_round", "Div", 2., 3.); row("mul_underflow", "Mul", -Double.MIN_VALUE, 0.5);
        for (double v : new double[]{nan, inf, -inf, 0x1p63, Math.nextDown(0x1p63), -0x1p63,
                -3.9, 3.9, -0., Double.MIN_VALUE}) row("cast_" + bits(v), "ToLong", v, 0.);
        for (long n : new long[]{Long.MIN_VALUE, Long.MAX_VALUE, (1L<<53)+1, (1L<<53)+3,
                -((1L<<53)+3), 0, 1}) row("long_" + n, "FromLong", 0., 0., 0., n);
        for (long n : new long[]{Long.MIN_VALUE,-1075,-1074,-1073,-1023,-1022,-1,0,1023,1024,Long.MAX_VALUE})
            row("power_" + n, "Pow2", 0., 0., 0., n);
        for (double v : new double[]{-inf, -Double.MAX_VALUE, -Double.MIN_VALUE, -0., 0.,
                Double.MIN_VALUE, Double.MAX_VALUE, inf, nan, -0.5, 0.5, -1023.75, 1023.75}) {
            for (String op : new String[]{"NextUp","NextDown","Floor","Ceil","Neg","Abs"})
                row(op + "_" + bits(v), op, v, 0.);
        }
        for (double[] ab : new double[][]{{-7.5, 2.}, {7.5,-2.}, {-8.,4.}, {-0.,1.},
                {1.,0.}, {inf,3.}, {3.,inf}, {1.,nan}, {nan,1.}, {Double.MAX_VALUE,3.},
                {0x1.8p-1022,3*Double.MIN_VALUE}, {5*Double.MIN_VALUE,2*Double.MIN_VALUE},
                {0x1.921fb54442d18p879, 0x1.123456789abcdp-900}})
            row("rem_" + bits(ab[0]) + "_" + bits(ab[1]), "Rem", ab[0], ab[1]);
        for (long n : new long[]{0x7ff0000000000001L,0xfff8000000000007L})
            row("nan_" + n, "FromBits", 0., 0., 0., n);
    }
}

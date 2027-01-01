use pikko_apps_core::calc::*;

const STD: CalcMode = CalcMode::Standard;
const SCI: CalcMode = CalcMode::Scientific;
const DEG: AngleMode = AngleMode::Degrees;
const RAD: AngleMode = AngleMode::Radians;

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn precedence() {
    assert_eq!(eval("2+3*4", STD, DEG), Ok(14.0));
    assert_eq!(eval("2+3×4", STD, DEG), Ok(14.0));
    assert_eq!(eval("10−4÷2", STD, DEG), Ok(8.0));
    assert_eq!(eval("(2+3)*4", STD, DEG), Ok(20.0));
    assert_eq!(eval("2^3^2", SCI, DEG), Ok(512.0));
    assert_eq!(eval("-2^2", SCI, DEG), Ok(-4.0));
}

#[test]
fn standard_percent_is_of_the_left_side() {
    assert_eq!(eval("200+10%", STD, DEG), Ok(220.0));
    assert_eq!(eval("200-10%", STD, DEG), Ok(180.0));
    assert_eq!(eval("50%", SCI, DEG), Ok(0.5));
}

#[test]
fn degrees_and_radians() {
    assert!(near(eval("sin(30)", SCI, DEG).unwrap(), 0.5, 1e-12));
    assert!(near(eval("cos(π)", SCI, RAD).unwrap(), -1.0, 1e-12));
    assert!(near(eval("asin(0.5)", SCI, DEG).unwrap(), 30.0, 1e-9));
    assert!(near(eval("ln(e)", SCI, DEG).unwrap(), 1.0, 1e-12));
    assert!(near(eval("log(1000)", SCI, DEG).unwrap(), 3.0, 1e-12));
}

#[test]
fn factorial() {
    assert_eq!(eval("5!", SCI, DEG), Ok(120.0));
    assert_eq!(eval("171!", SCI, DEG), Err(CalcError::Domain));
    assert_eq!(eval("2.5!", SCI, DEG), Err(CalcError::Domain));
}

#[test]
fn errors() {
    assert_eq!(eval("1/0", STD, DEG), Err(CalcError::DivideByZero));
    assert_eq!(eval("sqrt(0-1)", SCI, DEG), Err(CalcError::Domain));
    assert_eq!(eval("rm -rf /", STD, DEG), Err(CalcError::Syntax));
    assert_eq!(eval(&"9".repeat(300), STD, DEG), Err(CalcError::TooLong));
    assert_eq!(eval("10^400", SCI, DEG), Err(CalcError::Domain));
    assert_eq!(eval("2+", STD, DEG), Err(CalcError::Syntax));
    assert_eq!(eval("", STD, DEG), Err(CalcError::Syntax));
    assert_eq!(CalcError::DivideByZero.words(), "Cannot divide by zero");
    assert_eq!(CalcError::Syntax.words(), "That isn't a sum I can read");
    assert_eq!(CalcError::Domain.words(), "That has no answer");
    assert_eq!(CalcError::TooLong.words(), "That is too long");
}

#[test]
fn no_float_noise() {
    assert_eq!(format_number(0.1 + 0.2, Grouping::Western), "0.3");
}

#[test]
fn indian_grouping() {
    assert_eq!(format_number(12345678.0, Grouping::Indian), "1,23,45,678");
    assert_eq!(format_number(12345678.0, Grouping::Western), "12,345,678");
    assert_eq!(format_number(-1234.5, Grouping::Indian), "-1,234.5");
    assert_eq!(format_number(0.0, Grouping::Western), "0");
    assert_eq!(grouping_for_locale("ta_IN.UTF-8"), Grouping::Indian);
    assert_eq!(grouping_for_locale("pa_IN"), Grouping::Indian);
    assert_eq!(grouping_for_locale("en_US.UTF-8"), Grouping::Western);
}

#[test]
fn convert_units() {
    use Category::*;
    assert!(near(
        convert(Length, "km", "mi", 10.0).unwrap(),
        6.21371,
        1e-5
    ));
    assert!(near(convert(Mass, "kg", "lb", 2.0).unwrap(), 4.40924, 1e-4));
    assert!(near(
        convert(Temperature, "C", "F", 100.0).unwrap(),
        212.0,
        1e-9
    ));
    assert!(near(
        convert(Temperature, "F", "C", -40.0).unwrap(),
        -40.0,
        1e-9
    ));
    assert!(near(
        convert(Data, "GB", "MiB", 1.0).unwrap(),
        953.674,
        1e-3
    ));
    assert_eq!(convert(Length, "km", "parsec", 1.0), Err(CalcError::Syntax));
    for c in [Length, Mass, Temperature, Volume, Area, Speed, Data] {
        assert!(!units(c).is_empty());
    }
}

#[test]
fn history_caps_at_30_newest_first() {
    let mut h = History::new();
    for i in 0..35 {
        h.push(&format!("{i}+1"), &format!("{}", i + 1));
    }
    assert_eq!(h.rows().len(), 30);
    assert_eq!(h.rows()[0].expr, "34+1");
    assert_eq!(h.rows()[29].expr, "5+1");
}

#[test]
fn eval_text_is_formatted_with_the_grouping() {
    assert_eq!(
        eval_text("18500/4", STD, DEG, Grouping::Indian).unwrap(),
        "4,625"
    );
    assert_eq!(
        eval_text("12345678+0", STD, DEG, Grouping::Indian).unwrap(),
        "1,23,45,678"
    );
    assert_eq!(
        eval_text("12345678+0", STD, DEG, Grouping::Western).unwrap(),
        "12,345,678"
    );
    assert_eq!(
        eval_text("sin(30)", SCI, DEG, Grouping::Western).unwrap(),
        "0.5"
    );
    assert_eq!(
        eval_text("1/0", STD, DEG, Grouping::Western),
        Err(CalcError::DivideByZero)
    );
}

#[test]
fn convert_text_reads_a_typed_number() {
    use Category::*;
    let g = Grouping::Western;
    assert_eq!(
        convert_text(Temperature, "C", "F", "100", g).unwrap(),
        "212"
    );
    assert_eq!(convert_text(Data, "GB", "MB", "1,5", g).unwrap(), "15,000");
    assert_eq!(
        convert_text(Length, "km", "m", " 2.5 ", g).unwrap(),
        "2,500"
    );
    // Nothing typed is nothing to show, not an error.
    assert_eq!(convert_text(Length, "km", "m", "", g).unwrap(), "");
    for bad in ["abc", "1e", "--1", "1.2.3", "NaN", "inf", "1e999"] {
        assert_eq!(
            convert_text(Length, "km", "m", bad, g),
            Err(CalcError::Syntax),
            "{bad}"
        );
    }
    assert_eq!(
        convert_text(Length, "km", "parsec", "1", g),
        Err(CalcError::Syntax)
    );
}

#[test]
fn history_can_be_rebuilt_from_saved_rows() {
    let rows: Vec<HistoryRow> = (0..40)
        .map(|i| HistoryRow {
            expr: format!("{i}+1"),
            result: format!("{}", i + 1),
        })
        .collect();
    let h = History::from_rows(rows);
    assert_eq!(h.rows().len(), 30, "the cap holds for saved rows too");
    assert_eq!(h.rows()[0].expr, "0+1", "newest first, as saved");
    let mut h = h;
    h.push("9+9", "18");
    assert_eq!(h.rows()[0].expr, "9+9");
    assert_eq!(h.rows().len(), 30);
}

#[test]
fn history_clear_empties_it() {
    let mut h = History::new();
    h.push("1+1", "2");
    h.clear();
    assert!(h.rows().is_empty());
}

#[test]
fn an_answer_shown_with_an_exponent_can_be_carried_on_from() {
    let w = Grouping::Western;
    // The page writes such an answer out in digits (or as a bracket when it is
    // very long) and sends it with the next key.
    assert_eq!(
        eval_text("1000000000000+1", STD, DEG, w).as_deref(),
        Ok("1e+12")
    );
    assert_eq!(eval_text("0.0000001×2", STD, DEG, w).as_deref(), Ok("2e-7"));
    assert_eq!(
        eval_text("(1×10^100)×2", SCI, DEG, w).as_deref(),
        Ok("2e+100")
    );
    assert_eq!(eval_text("(1×10^−7)×2", SCI, DEG, w).as_deref(), Ok("2e-7"));
}

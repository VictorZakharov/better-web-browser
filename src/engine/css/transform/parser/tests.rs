use super::*;

#[test]
fn nested_math_keeps_coordinate_and_font_bases() {
    let parsed = parse_transform("translate(min(50%, 30px), calc(1em + 2px))").unwrap();
    assert_eq!(parsed.resolve(100.0, 80.0, 20.0), (30.0, 22.0));
    assert_eq!(parsed.resolve(40.0, 80.0, 10.0), (20.0, 12.0));
    let matrix =
        parse_transform("matrix(calc(1), sqrt(0), 0, 1, round(12, 10), calc(20))").unwrap();
    assert_eq!(matrix.resolve(100.0, 80.0, 20.0), (10.0, 20.0));
}

#[test]
fn css_tokens_allow_escaped_names_and_comments() {
    let parsed = parse_transform(r"translat\65x(/* coordinate */ min(20px, 30px))").unwrap();
    assert_eq!(parsed.resolve(100.0, 80.0, 16.0), (20.0, 0.0));
    assert!(parse_transform("NONE").unwrap().is_none());
}

#[test]
fn invalid_coordinate_invalidates_the_entire_declaration() {
    for value in [
        "translate(10px, auto)",
        "translate(auto)",
        "translate(10px, junk)",
        "translate(10px 20px)",
        "translate(10px,)",
        "translate(,10px)",
        "translate(10px, calc(1s))",
        "translateX(10px, 20px)",
        "translate(10px junk",
        "matrix(1, 0, 0, 1, 10%, 0)",
        "matrix(1,0,0,1,calc(10px),0)",
        "rotate(1)",
        "scale(1px)",
        "scale(1 2)",
        "skew(10%)",
        "matrix(1,0,0,1,0,NaN)",
        "rotateX(20deg)",
        "translate3d(1px, 2px)",
        "translate3d(1px, 2px, 10%)",
        "translate3d(1px, 2px, auto)",
        "translate3d(1px 2px 0)",
        "translateZ(5%)",
        "translateZ(3)",
        "scale3d(1, 2)",
        "scale3d(1, 2, 1px)",
        "rotate3d(1, 0, 0, 20deg)",
        "perspective(100px)",
    ] {
        assert!(parse_transform(value).is_none(), "{value}");
    }
}

#[test]
fn scale_rotation_and_skew_admit_real_nonidentity_2d_matrices() {
    let parsed = parse_transform("translate(10px, 20px) scaleX(25%) scaleY(-2)").unwrap();
    assert_eq!(
        parsed.matrix(100.0, 80.0, 16.0).0,
        [0.25, 0.0, 0.0, -2.0, 10.0, 20.0]
    );
    assert_eq!(
        parse_transform("scale(0)")
            .unwrap()
            .matrix(100.0, 80.0, 16.0)
            .0,
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
    assert!(parse_transform("matrix(1, 0.000001, 0, 1, 0, 0)").is_some());
    let rotation = parse_transform("rotate(.25turn)")
        .unwrap()
        .matrix(100.0, 80.0, 16.0);
    let (x, y) = rotation.point(10.0, 0.0);
    assert!(x.abs() < 0.00001 && (y - 10.0).abs() < 0.00001);
    assert!(parse_transform("skewX(calc(45deg))").is_some());
}

#[test]
fn three_dimensional_functions_within_the_page_are_their_flat_ones() {
    for (deep, flat) in [
        ("translate3d(10px, 50%, 0)", "translate(10px, 50%)"),
        (
            "TRANSLATE3D(calc(4px * -.35), 1em, 30px)",
            "translate(-1.4px, 1em)",
        ),
        ("translateZ(0)", "translate(0px)"),
        (
            "scale3d(2, .5, 3) rotateZ(30deg)",
            "scale(2, .5) rotate(30deg)",
        ),
        ("scaleZ(4)", "scale(1)"),
    ] {
        let matrix = |value| parse_transform(value).unwrap().matrix(100.0, 80.0, 16.0);
        assert_eq!(matrix(deep), matrix(flat), "{deep}");
        // Even one that moves nothing establishes a containing block and stacking context.
        assert!(!parse_transform(deep).unwrap().is_none(), "{deep}");
    }
}

#[test]
fn end_of_input_closes_functions_but_does_not_supply_missing_arguments() {
    // CSS Syntax's consume-a-function algorithm returns the function at EOF.
    // The transform grammar must still validate all of its coordinates.
    let parsed = parse_transform("translate(10px").unwrap();
    assert_eq!(parsed.resolve(100.0, 80.0, 16.0), (10.0, 0.0));
    for value in ["translate(", "translate(10px,", "translate(10px, auto"] {
        assert!(parse_transform(value).is_none(), "{value}");
    }
}

#[test]
fn function_count_and_source_length_are_bounded() {
    assert!(parse_transform(&"translateX(1px) ".repeat(64)).is_some());
    assert!(parse_transform(&"translateX(1px) ".repeat(65)).is_none());
    assert!(parse_transform(&format!("translateX(1px/*{}*/)", "x".repeat(16_384))).is_none());
}

use super::*;
use crate::engine::font::decode_web_font;

fn ahem(family: &str, range: &str) -> WebFont {
    let face = WebFontFace {
        family: family.into(),
        weight: 400,
        weight_min: 400.0,
        weight_max: 400.0,
        features: Default::default(),
        italic: false,
        url: "https://example.test/ahem.ttf".into(),
        fallback_urls: Vec::new(),
        unicode_range: "U+0-10FFFF".into(),
    };
    let mut font = decode_web_font(
        &face,
        include_bytes!("../../../../../../tests/canvas/fonts/ahem.ttf"),
    )
    .unwrap();
    font.unicode_ranges = UnicodeRanges::parse(range).unwrap();
    font
}

fn spec(family: &str) -> FontSpec {
    FontSpec {
        family: family.into(),
        size: 20.0,
        weight: 400,
        italic: false,
        underline: false,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        rtl: false,
        kerning: true,
        variants: Default::default(),
        features: Default::default(),
    }
}

#[test]
fn equal_style_subsets_select_distinct_real_blobs_and_excluded_text_falls_back() {
    let mut catalog = FontCatalog::new();
    let upper = ahem("SubsetAhem", "U+41-5A");
    let lower = ahem("SubsetAhem", "U+61-7A");
    catalog.register_web_fonts(&[upper, lower]);
    let spec = spec("SubsetAhem");
    let a = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "A")
        .unwrap();
    let b = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "b")
        .unwrap();
    let digit = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "0")
        .unwrap();
    assert_ne!(a.instance.blob_id, b.instance.blob_id);
    assert_ne!(digit.instance.blob_id, a.instance.blob_id);
    assert_ne!(digit.instance.blob_id, b.instance.blob_id);
    assert!(a.font.charmap().unwrap().map('A').unwrap() != 0);
    assert!(b.font.charmap().unwrap().map('b').unwrap() != 0);
}

#[test]
fn range_mutation_invalidates_font_selection_without_changing_byte_identity() {
    let mut catalog = FontCatalog::new();
    let mut font = ahem("MutableSubset", "U+41");
    let spec = spec("MutableSubset");
    catalog.register_web_fonts(&[font.clone()]);
    let prior = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "A")
        .unwrap();
    font.unicode_ranges = UnicodeRanges::parse("U+42").unwrap();
    assert!(catalog.register_web_fonts(&[font.clone()]));
    let next = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "A")
        .unwrap();
    assert_ne!(prior.instance.blob_id, next.instance.blob_id);
    assert!(!catalog.register_web_fonts(&[font]));
}

#[test]
fn ignorable_cluster_controls_do_not_require_descriptor_coverage() {
    let mut catalog = FontCatalog::new();
    catalog.register_web_fonts(&[ahem("ControlSubset", "U+41")]);
    let spec = spec("ControlSubset");
    let a = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "A")
        .unwrap();
    let joined = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "A\u{200d}")
        .unwrap();
    assert_eq!(a.instance, joined.instance);
}

/// Ahem with one more table: `fvar` with the given axis (tag, minimum, default, maximum).
fn variable_ahem(weight: u16, italic: bool, axis: (&[u8; 4], i32, i32, i32)) -> WebFont {
    let mut font = ahem("VariableAhem", "U+0-10FFFF");
    let (tag, minimum, default, maximum) = axis;
    let mut fvar = Vec::new();
    for value in [1_u16, 0, 16, 2, 1, 20, 0, 8] {
        fvar.extend(value.to_be_bytes());
    }
    fvar.extend(tag);
    for value in [minimum, default, maximum] {
        fvar.extend((value << 16).to_be_bytes());
    }
    fvar.extend([0, 0, 1, 0]);

    let original = font.sfnt.to_vec();
    let count = usize::from(u16::from_be_bytes([original[4], original[5]]));
    let directory = 12 + count * 16;
    let mut records = original[12..directory]
        .chunks(16)
        .map(|record| {
            let mut record: [u8; 16] = record.try_into().unwrap();
            let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) + 16;
            record[8..12].copy_from_slice(&offset.to_be_bytes());
            record
        })
        .collect::<Vec<_>>();
    let mut record = [0; 16];
    record[..4].copy_from_slice(b"fvar");
    record[8..12].copy_from_slice(&(original.len() as u32 + 16).to_be_bytes());
    record[12..].copy_from_slice(&(fvar.len() as u32).to_be_bytes());
    records.push(record);
    records.sort_by_key(|record| <[u8; 4]>::try_from(&record[..4]).unwrap());

    let mut sfnt = original[..12].to_vec();
    sfnt[4..6].copy_from_slice(&(count as u16 + 1).to_be_bytes());
    sfnt.extend(records.concat());
    sfnt.extend(&original[directory..]);
    sfnt.extend(fvar);
    font.sfnt = sfnt.into();
    font.weight = weight;
    font.italic = italic;
    font
}

fn applied_axes(font: WebFont, weight: u16, italic: bool) -> (Vec<(String, f32)>, bool) {
    let mut catalog = FontCatalog::new();
    let spec = FontSpec {
        weight,
        italic,
        ..spec(&font.family)
    };
    catalog.register_web_fonts(&[font]);
    let selected = catalog
        .select(&spec.family, &spec, UnicodeScript::Latin, "A")
        .unwrap();
    let synthesis = selected.font.synthesis;
    let axes = synthesis
        .variation_settings()
        .iter()
        .map(|(tag, value)| (tag.to_string(), *value))
        .collect();
    (axes, synthesis.embolden())
}

#[test]
fn variable_file_gets_the_requested_weight_even_when_the_descriptor_names_it() {
    let wght = (b"wght", 100, 400, 900);
    for (descriptor, requested) in [(600, 600), (400, 400), (400, 700)] {
        assert_eq!(
            applied_axes(variable_ahem(descriptor, false, wght), requested, false),
            (vec![("wght".into(), f32::from(requested))], false),
            "{descriptor} {requested}"
        );
    }
}

#[test]
fn variable_file_slants_when_the_descriptor_says_italic() {
    let slnt = (b"slnt", -10, 0, 0);
    let (axes, _) = applied_axes(variable_ahem(400, true, slnt), 400, true);
    assert_eq!(axes.len(), 1);
    assert_eq!(axes[0].0, "slnt");
    assert_eq!(
        applied_axes(variable_ahem(400, false, slnt), 400, false).0,
        []
    );
}

#[test]
fn static_file_keeps_its_descriptor_weight() {
    let mut bold = ahem("StaticAhem", "U+0-10FFFF");
    bold.weight = 700;
    assert_eq!(applied_axes(bold, 700, false), (vec![], false));
    let regular = ahem("StaticAhem", "U+0-10FFFF");
    assert_eq!(applied_axes(regular, 700, false), (vec![], true));
}

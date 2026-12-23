//! Light ink and what lies under it (`docs/questions.md` Q29, points 1 to 3): the chalk of a
//! blackboard turned off, or any white ink of a dark paper that is not drawn, comes out black, in
//! every format; white ink that can be read, or that hides what is under it, stays white. And the
//! highlighter follows what is seen, not the paper under an image.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ardoise_core::note::{
    Background, BackgroundImage, EquationBody, ImageRect, Layer, Note, Origin, PageObject,
    PageSize, Paper, Template, TextBody, Timing,
};
use ardoise_ink::{Point, Rgba, Stroke, Tool};
use ardoise_render::{
    Backdrop, Image, NoteView, PageCanvas, PdfOptions, Picture, RenderOptions, SvgOptions,
    encode_png, note_to_svg, notes_to_pdf, render_note, render_note_transparent,
};
use ardoise_text::FontFamily;

const PAGE: PageSize = PageSize {
    width: 4000,
    height: 2000,
};
/// The page is 200 × 100 px.
const SCALE: f32 = 0.05;
const BLACK: [u8; 3] = [0; 3];
const WHITE: [u8; 3] = [255; 3];
const WHOLE_PAGE: ImageRect = ImageRect {
    x: 0.0,
    y: 0.0,
    width: 4000.0,
    height: 2000.0,
};

/// A thick level line across the middle of the page.
fn line(tool: Tool, color: Rgba) -> Stroke {
    Stroke {
        tool,
        color,
        width: 400.0,
        layer: 0,
        points: (0..=20)
            .map(|i| Point {
                x: 500.0 + 150.0 * i as f32,
                y: 1000.0,
                pressure: 1.0,
                t: i * 5,
            })
            .collect(),
    }
}

fn note(paper: Paper, strokes: Vec<Stroke>) -> Note {
    Note {
        id: "00000000-0000-4000-8000-000000000001".into(),
        title: "craie".into(),
        created: 0,
        modified: 0,
        page: PAGE,
        background: Background {
            paper,
            template: Template::Blank,
            texture: false,
        },
        background_image: None,
        tags: vec![],
        favorite: false,
        layers: vec![Layer {
            name: "1".into(),
            visible: true,
        }],
        strokes,
        objects: Vec::new(),
        timing: Timing::Recorded,
        origin: Origin::Ardoise,
    }
}

/// `note` with an image of one colour over `rect`.
fn covered(mut note: Note, rgba: [u8; 4], rect: ImageRect, opacity: f32) -> (Note, Picture) {
    note.background_image = Some(BackgroundImage {
        name: "fiche.png".into(),
        pdf_page: None,
        rect,
        quarter_turns: 0,
        opacity,
    });
    let image = Image {
        width: 40,
        height: 20,
        pixels: rgba.repeat(40 * 20),
    };
    let picture = Picture::decode(encode_png(&image).unwrap()).unwrap();
    (note, picture)
}

/// The darkest colour in the middle of the line on a rendered page: the ink's when it is black,
/// also through the grain of the chalk; else that of white ink, or of what shows through its grain.
fn middle(image: &Image) -> [u8; 3] {
    let over_white = |[r, g, b, a]: [u8; 4]| {
        // Nothing drawn there: white, as in a document.
        [r, g, b].map(|v| ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8)
    };
    (45..55)
        .flat_map(|y| (60..140).map(move |x| (x, y)))
        .map(|(x, y)| over_white(image.pixel(x, y).unwrap()))
        .min_by_key(|rgb| rgb.iter().map(|&v| u32::from(v)).sum::<u32>())
        .unwrap()
}

/// The colour of the last fill of the SVG: the ink's, drawn after the page.
fn svg_ink(view: NoteView<'_>, background: bool) -> [u8; 3] {
    let svg = note_to_svg(
        view,
        &SvgOptions {
            background,
            ..SvgOptions::default()
        },
    );
    let (_, last) = svg.rsplit_once("<path ").expect("ink");
    let (_, fill) = last.split_once("fill=\"#").expect("a fill");
    let hex = u32::from_str_radix(&fill[..6], 16).unwrap();
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

/// The colour of the last fill of the PDF's page.
fn pdf_ink(view: NoteView<'_>, background: bool) -> [u8; 3] {
    let options = PdfOptions {
        background,
        ..PdfOptions::default()
    };
    let bytes = notes_to_pdf(&[view], &options).unwrap();
    let document = lopdf::Document::load_mem(&bytes).unwrap();
    let page = document.page_iter().next().unwrap();
    let content = document.get_page_content_with_limit(page, 1 << 24).unwrap();
    let operations = lopdf::content::Content::decode(&content)
        .unwrap()
        .operations;
    let colour = operations
        .iter()
        .rfind(|op| op.operator == "rg")
        .expect("ink");
    let parts: Vec<u8> = colour
        .operands
        .iter()
        .map(|v| match v {
            lopdf::Object::Integer(i) => (*i * 255) as u8,
            lopdf::Object::Real(r) => (*r * 255.0).round() as u8,
            other => panic!("not a number: {other:?}"),
        })
        .collect();
    parts.try_into().unwrap()
}

/// The ink of a note of one stroke or one object, the same in every format: black (`true`) or
/// white.
fn is_black(view: NoteView<'_>, background: bool) -> bool {
    let vector = svg_ink(view, background);
    assert_eq!(pdf_ink(view, background), vector);
    assert!([BLACK, WHITE].contains(&vector), "{vector:?}");
    let options = RenderOptions {
        scale: SCALE,
        background,
    };
    let [r, ..] = middle(&render_note(view, &options).unwrap());
    let black = vector == BLACK;
    assert_eq!(r < 25, black, "{r} on the image, {vector:?} in the files");
    black
}

/// What a page turned back to `paper` shows of the chalk written on the blackboard.
#[test]
fn chalk_is_drawn_black_once_the_blackboard_is_off() {
    let chalk = |paper| note(paper, vec![line(Tool::Chalk, Rgba::WHITE)]);
    assert!(is_black((&chalk(Paper::White)).into(), true));
    assert!(is_black((&chalk(Paper::Cream)).into(), true));
    assert!(!is_black((&chalk(Paper::Slate)).into(), true));
    // Left on slate, exported or printed without it.
    assert!(is_black((&chalk(Paper::Slate)).into(), false));
    // A worksheet over the page, whichever paper is under it.
    for paper in [Paper::White, Paper::Slate] {
        let (n, sheet) = covered(chalk(paper), [250, 250, 252, 255], WHOLE_PAGE, 1.0);
        assert!(is_black(NoteView::new(&n, Some(&sheet)), true), "{paper:?}");
        // Without its pixels, no image is drawn: the paper alone counts.
        assert_eq!(is_black((&n).into(), true), paper == Paper::White);
    }
    // The other colours do not change.
    let yellow = [0xff, 0xf0, 0x9a];
    let n = note(
        Paper::White,
        vec![line(Tool::Chalk, Rgba::rgb(0xff, 0xf0, 0x9a))],
    );
    assert_eq!(svg_ink((&n).into(), true), yellow);
    assert_eq!(pdf_ink((&n).into(), false), yellow);
}

#[test]
fn white_ink_of_a_dark_paper_comes_out_black_without_it() {
    let night = Paper::Custom(Rgba::rgb(20, 30, 70));
    for paper in [Paper::Slate, night] {
        let n = note(paper, vec![line(Tool::Ballpoint, Rgba::WHITE)]);
        assert!(!is_black((&n).into(), true));
        assert!(is_black((&n).into(), false));
        // The clipboard's image and the PNG without a page.
        let clear = render_note_transparent(&n, SCALE).unwrap();
        assert_eq!(middle(&clear), BLACK);
        assert_eq!(clear.pixel(100, 50), Some([0, 0, 0, 255]));
        let canvas = PageCanvas::new(&n, SCALE, Backdrop::White);
        let mut canvas = canvas.unwrap();
        canvas.draw_stroke(&n.strokes[0]);
        assert_eq!(middle(&canvas.to_image()), BLACK);
    }
    // The alpha of a translucent ink is kept.
    let half = Rgba {
        a: 128,
        ..Rgba::WHITE
    };
    let n = note(Paper::Slate, vec![line(Tool::Ballpoint, half)]);
    let clear = render_note_transparent(&n, SCALE).unwrap();
    assert_eq!(clear.pixel(100, 50), Some([0, 0, 0, 128]));
}

#[test]
fn typed_text_and_equations_follow_the_paper_only() {
    let text = PageObject::text(
        "t",
        0,
        0,
        300.0,
        300.0,
        TextBody {
            text: "\u{2588}".into(),
            font: FontFamily::Andika,
            bold: true,
            size: 1400.0,
            color: Rgba::WHITE,
            wrap_width: None,
        },
    );
    let equation = PageObject::equation(
        "e",
        0,
        0,
        [500.0, 500.0],
        1.0,
        EquationBody {
            latex: "x".into(),
            path: "M0 0L3000 0L3000 1000L0 1000Z".into(),
            color: Rgba::WHITE,
        },
    );
    for (object, solid) in [(text, false), (equation, true)] {
        let on = |paper| {
            let mut n = note(paper, vec![]);
            n.objects = vec![object.clone()];
            n
        };
        for (paper, background, black) in [
            (Paper::Slate, true, false),
            (Paper::Slate, false, true),
            // White text hiding something, on white paper.
            (Paper::White, true, false),
            (Paper::White, false, false),
        ] {
            let n = on(paper);
            let expected = if black { BLACK } else { WHITE };
            assert_eq!(svg_ink((&n).into(), background), expected, "{paper:?}");
            let options = RenderOptions {
                scale: SCALE,
                background,
            };
            if solid {
                assert_eq!(middle(&render_note(&n, &options).unwrap()), expected);
                assert_eq!(is_black((&n).into(), background), black);
            }
        }
    }
}

/// White ballpoint over black ink on white paper hides it, as correction fluid does: it stays
/// white, with or without the paper.
#[test]
fn white_ink_used_as_correction_fluid_stays_white() {
    for paper in [Paper::White, Paper::Cream] {
        let n = note(
            paper,
            vec![
                line(Tool::Ballpoint, Rgba::BLACK),
                line(Tool::Ballpoint, Rgba::WHITE),
            ],
        );
        for background in [true, false] {
            assert!(!is_black((&n).into(), background), "{paper:?} {background}");
        }
        let clear = render_note_transparent(&n, SCALE).unwrap();
        assert_eq!(clear.pixel(100, 50), Some([255; 4]));
    }
}

#[test]
fn white_ink_on_kraft_stays_white() {
    for tool in [Tool::Ballpoint, Tool::Chalk] {
        let n = note(Paper::Kraft, vec![line(tool, Rgba::WHITE)]);
        assert!(!is_black((&n).into(), true), "{tool:?}");
    }
}

/// White annotations on a dark photo, over white paper or slate.
#[test]
fn white_ink_on_a_dark_photo_stays_white() {
    for paper in [Paper::White, Paper::Slate] {
        for tool in [Tool::Ballpoint, Tool::Chalk] {
            let n = note(paper, vec![line(tool, Rgba::WHITE)]);
            let (n, photo) = covered(n, [70, 60, 50, 255], WHOLE_PAGE, 1.0);
            assert!(!is_black(NoteView::new(&n, Some(&photo)), true));
        }
    }
}

/// The tone of a page: how much of it the image covers, its opacity and its own transparency.
#[test]
fn the_image_counts_for_what_it_covers() {
    let on = |paper, rgba, rect, opacity| {
        let n = note(paper, vec![line(Tool::Chalk, Rgba::WHITE)]);
        let (n, picture) = covered(n, rgba, rect, opacity);
        let view = NoteView::new(&n, Some(&picture));
        (view.ground().is_dark(), is_black(view, true))
    };
    let sheet = [255, 255, 255, 255];
    assert_eq!(on(Paper::Slate, sheet, WHOLE_PAGE, 1.0), (false, true));
    // Half the page, reaching beyond it: half slate, neither dark nor light; the chalk is read on
    // the slate.
    let half = ImageRect {
        x: -4000.0,
        width: 6000.0,
        ..WHOLE_PAGE
    };
    assert_eq!(on(Paper::Slate, sheet, half, 1.0), (false, false));
    // A corner, a faint sheet, a drawing on a transparent page: still a blackboard.
    let corner = ImageRect {
        width: 1000.0,
        height: 800.0,
        ..WHOLE_PAGE
    };
    assert_eq!(on(Paper::Slate, sheet, corner, 1.0), (true, false));
    assert_eq!(on(Paper::Slate, sheet, WHOLE_PAGE, 0.2), (true, false));
    let clear = [255, 255, 255, 30];
    assert_eq!(on(Paper::Slate, clear, WHOLE_PAGE, 1.0), (true, false));
    // Off the page: as if there were none.
    let away = ImageRect {
        x: 5000.0,
        ..WHOLE_PAGE
    };
    assert_eq!(on(Paper::Slate, sheet, away, 1.0), (true, false));
}

/// The highlighter on a dark paper covered by a white sheet darkens it, as on any light page: it
/// lightened it, which nobody can see on white.
#[test]
fn the_highlighter_shows_on_a_white_sheet_over_slate() {
    let marker = line(Tool::Highlighter, Rgba::rgb(255, 230, 46));
    let n = note(Paper::Slate, vec![marker]);
    let (n, sheet) = covered(n, [255, 255, 255, 255], WHOLE_PAGE, 1.0);
    let view = NoteView::new(&n, Some(&sheet));
    let options = RenderOptions {
        scale: SCALE,
        background: true,
    };
    let [r, g, b] = middle(&render_note(view, &options).unwrap());
    assert!(r > 200 && g > 180 && b < 160, "{r} {g} {b}");
    let svg = note_to_svg(view, &SvgOptions::default());
    assert!(svg.contains("mix-blend-mode:multiply") && !svg.contains("mix-blend-mode:screen"));
}

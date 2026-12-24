//! Light ink and what lies under it (`docs/questions.md` Q29, points 1 to 3): the chalk of a
//! blackboard turned off, or any white ink left without the background it was read on, comes out
//! black, in every format; white ink that can be read, or that hides what is under it, stays
//! white. And the highlighter follows what is seen, not the paper under an image. Each stroke goes
//! by what is under its first point: a worksheet, as live mode places it, leaves margins.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ardoise_core::note::{
    A4_LANDSCAPE, Background, BackgroundImage, EquationBody, ImageFit, ImageRect, Layer, Note,
    Origin, PageObject, PageSize, Paper, Template, TextBody, Timing,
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

/// `note` with an image placed so.
fn placed(mut note: Note, rect: ImageRect, quarter_turns: u8, opacity: f32) -> Note {
    note.background_image = Some(BackgroundImage {
        name: "fiche.png".into(),
        pdf_page: None,
        rect,
        quarter_turns,
        opacity,
    });
    note
}

/// A 40 × 20 image, `rgba` telling the colour of each pixel.
fn pixels(rgba: impl Fn((u32, u32)) -> [u8; 4]) -> Picture {
    let image = Image {
        width: 40,
        height: 20,
        pixels: (0..20)
            .flat_map(|y| (0..40).map(move |x| (x, y)))
            .flat_map(rgba)
            .collect(),
    };
    Picture::decode(encode_png(&image).unwrap()).unwrap()
}

/// `note` with an image of one colour over `rect`.
fn covered(note: Note, rgba: [u8; 4], rect: ImageRect, opacity: f32) -> (Note, Picture) {
    (placed(note, rect, 0, opacity), pixels(|_| rgba))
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
fn white_ink_on_kraft_stays_white_as_long_as_the_kraft_is_there() {
    for tool in [Tool::Ballpoint, Tool::Chalk] {
        let n = note(Paper::Kraft, vec![line(tool, Rgba::WHITE)]);
        assert!(!is_black((&n).into(), true), "{tool:?}");
        // On the white of a sheet printed without its kraft, it could not be read.
        assert!(is_black((&n).into(), false), "{tool:?}");
    }
}

/// White annotations on a dark photo, over white paper or slate: read on the photo, and black
/// without it.
#[test]
fn white_ink_on_a_dark_photo_stays_white_as_long_as_the_photo_is_there() {
    for paper in [Paper::White, Paper::Slate] {
        for tool in [Tool::Ballpoint, Tool::Chalk] {
            let n = note(paper, vec![line(tool, Rgba::WHITE)]);
            let (n, photo) = covered(n, [70, 60, 50, 255], WHOLE_PAGE, 1.0);
            let view = NoteView::new(&n, Some(&photo));
            assert!(!is_black(view, true), "{paper:?} {tool:?}");
            assert!(is_black(view, false), "{paper:?} {tool:?}");
            // The PNG without a page.
            let clear = render_note_transparent(view, SCALE).unwrap();
            // Chalk is not opaque everywhere.
            assert!(middle(&clear)[0] < 40, "{paper:?} {tool:?}");
        }
    }
}

/// A short thick line of `tool` from `(x, y)` to the right, on an A4 page.
fn dash(tool: Tool, color: Rgba, x: f32, y: f32, length: f32) -> Stroke {
    Stroke {
        tool,
        color,
        width: 600.0,
        layer: 0,
        points: (0..=20)
            .map(|i| Point {
                x: x + length * i as f32 / 20.0,
                y,
                pressure: 1.0,
                t: i * 5,
            })
            .collect(),
    }
}

/// The colours of the inks of `view`, bottom first, as the SVG draws them (the highlighter's blend
/// apart), checked against the image: where each stroke starts, the image has its colour.
fn inks(view: NoteView<'_>, background: bool) -> Vec<[u8; 3]> {
    let options = SvgOptions {
        background,
        ..SvgOptions::default()
    };
    let svg = note_to_svg(view, &options);
    let fills: Vec<[u8; 3]> = svg
        .split("<path ")
        .skip(1)
        .map(|path| {
            let (_, fill) = path.split_once("fill=\"#").expect("a fill");
            let hex = u32::from_str_radix(&fill[..6], 16).unwrap();
            [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
        })
        .collect();
    let inks = fills[fills.len() - view.note.strokes.len()..].to_vec();
    let scale = 0.04;
    let image = render_note(view, &RenderOptions { scale, background }).unwrap();
    for (stroke, ink) in view.note.strokes.iter().zip(&inks) {
        // Among the pixels around the second point, one at least is not a hole of the grain (nor is
        // chalk quite opaque).
        let at = stroke.points[1];
        let (x, y) = ((at.x * scale) as u32, (at.y * scale) as u32);
        let near = (y - 4..y + 4)
            .flat_map(|y| (x..x + 6).map(move |x| (x, y)))
            .any(|(x, y)| {
                let [r, ..] = image.pixel(x, y).unwrap();
                if ink[0] == 0 { r < 60 } else { r > 200 }
            });
        assert!(near, "{ink:?} is not on the image");
    }
    inks
}

/// `note` with an A4 portrait page of a PDF, of colour `rgba`, as live mode and the editor place it:
/// whole, in the middle, so that the paper shows on both sides.
fn with_worksheet(mut note: Note, rgba: [u8; 4], fit: ImageFit) -> (Note, Picture) {
    note.page = A4_LANDSCAPE;
    let (width, height) = (50, 71);
    let image = Image {
        width,
        height,
        pixels: rgba.repeat((width * height) as usize),
    };
    note.background_image = Some(BackgroundImage {
        name: "fiche.pdf".into(),
        pdf_page: Some(1),
        rect: ImageRect::fit(A4_LANDSCAPE, (width, height), fit),
        quarter_turns: 0,
        opacity: 1.0,
    });
    let picture = Picture::decode(encode_png(&image).unwrap()).unwrap();
    (note, picture)
}

/// In the margin of an A4 landscape page under a portrait worksheet, and on the worksheet.
const MARGIN: (f32, f32) = (1500.0, 5000.0);
const SHEET: (f32, f32) = (12_000.0, 5000.0);

fn in_both(tool: Tool, color: Rgba) -> Vec<Stroke> {
    [MARGIN, SHEET]
        .map(|(x, y)| dash(tool, color, x, y, 2500.0))
        .to_vec()
}

/// The way an A4 portrait worksheet lies on a landscape page, half of it uncovered: chalk is black on
/// the sheet, and goes by the paper beside it.
#[test]
fn chalk_goes_by_the_worksheet_and_by_the_paper_beside_it() {
    let chalk = in_both(Tool::Chalk, Rgba::WHITE);
    // A clean page, a photo of one, a page full of text.
    for grey in [250, 180, 156] {
        let sheet = [grey, grey, grey, 255];
        for (paper, margin) in [
            (Paper::Slate, WHITE),
            (Paper::White, BLACK),
            (Paper::Kraft, WHITE),
        ] {
            let (n, picture) = with_worksheet(note(paper, chalk.clone()), sheet, ImageFit::Contain);
            let rect = n.background_image.as_ref().unwrap().rect;
            let share = rect.width / A4_LANDSCAPE.width as f32;
            assert!((0.45..0.55).contains(&share), "{share}");
            let view = NoteView::new(&n, Some(&picture));
            assert_eq!(inks(view, true), [margin, BLACK], "{paper:?} {grey}");
            // Without the background, both are on white.
            assert_eq!(inks(view, false), [BLACK, BLACK], "{paper:?} {grey}");
        }
    }
    // A sheet over the whole page, or reaching beyond it.
    for fit in [ImageFit::Cover, ImageFit::Stretch] {
        let n = note(Paper::Slate, chalk.clone());
        let (n, picture) = with_worksheet(n, [250, 250, 250, 255], fit);
        assert_eq!(
            inks(NoteView::new(&n, Some(&picture)), true),
            [BLACK, BLACK],
            "{fit:?}"
        );
    }
}

/// The other way round: a dark photo in the middle of a white page.
#[test]
fn chalk_is_white_on_a_dark_photo_and_black_in_its_white_margins() {
    let photo = [50, 60, 40, 255];
    let chalk = note(Paper::White, in_both(Tool::Chalk, Rgba::WHITE));
    let (n, picture) = with_worksheet(chalk, photo, ImageFit::Contain);
    let view = NoteView::new(&n, Some(&picture));
    assert_eq!(inks(view, true), [BLACK, WHITE]);
    assert_eq!(inks(view, false), [BLACK, BLACK]);
    // White ballpoint: correction fluid in the margin, to be read on the photo.
    let pen = note(Paper::White, in_both(Tool::Ballpoint, Rgba::WHITE));
    let (n, picture) = with_worksheet(pen, photo, ImageFit::Contain);
    let view = NoteView::new(&n, Some(&picture));
    assert_eq!(inks(view, true), [WHITE, WHITE]);
    assert_eq!(inks(view, false), [WHITE, BLACK]);
}

/// Correction fluid on a white worksheet laid over slate hides what is under it; beside it, on the
/// slate, white ballpoint is there to be read.
#[test]
fn white_ballpoint_on_a_worksheet_over_slate_stays_white() {
    let pen = note(Paper::Slate, in_both(Tool::Ballpoint, Rgba::WHITE));
    let (n, picture) = with_worksheet(pen, [250, 250, 250, 255], ImageFit::Contain);
    let view = NoteView::new(&n, Some(&picture));
    assert_eq!(inks(view, true), [WHITE, WHITE]);
    assert_eq!(inks(view, false), [BLACK, WHITE]);
}

/// A stroke that starts in the margin and goes over the worksheet keeps the colour of the margin, as
/// it did while it was written.
#[test]
fn a_stroke_keeps_the_colour_of_where_it_starts() {
    let from_margin = dash(Tool::Chalk, Rgba::WHITE, MARGIN.0, 5000.0, 14_000.0);
    let mut from_sheet = dash(Tool::Chalk, Rgba::WHITE, 15_500.0, 10_000.0, 1.0);
    for (point, of_margin) in from_sheet.points.iter_mut().zip(&from_margin.points) {
        point.x -= of_margin.x - MARGIN.0;
    }
    let n = note(Paper::Slate, vec![from_margin, from_sheet]);
    let (n, picture) = with_worksheet(n, [250, 250, 250, 255], ImageFit::Contain);
    let view = NoteView::new(&n, Some(&picture));
    assert_eq!(inks(view, true), [WHITE, BLACK]);

    // Growing on a canvas, it has the colour of the whole stroke from its first points.
    let blank = PageCanvas::new(view, 0.04, Backdrop::Paper).unwrap();
    for (stroke, black) in n.strokes.iter().zip([false, true]) {
        for points in [3, 10, stroke.points.len()] {
            let mut canvas = blank.clone();
            canvas.draw_stroke_prefix(stroke, points);
            let at = stroke.points[1];
            let (x, y) = ((at.x * 0.04) as u32, (at.y * 0.04) as u32);
            let image = canvas.to_image();
            let light = (y - 4..y + 4)
                .flat_map(|y| (x - 3..x + 3).map(move |x| (x, y)))
                .map(|(x, y)| image.pixel(x, y).unwrap()[0]);
            // White on the slate, black on the sheet, through the grain.
            if black {
                assert!(light.min().unwrap() < 60, "{points}");
            } else {
                assert!(light.max().unwrap() > 200, "{points}");
            }
        }
    }
}

/// What an image makes of the page where it is: its opacity, its own transparency.
#[test]
fn a_faint_or_transparent_image_leaves_the_ink_to_the_paper() {
    let on = |paper, rgba, opacity| {
        let n = note(paper, vec![line(Tool::Chalk, Rgba::WHITE)]);
        let (n, picture) = covered(n, rgba, WHOLE_PAGE, opacity);
        let view = NoteView::new(&n, Some(&picture));
        let start = &n.strokes[0].points[0];
        (
            view.ground().is_dark_at([start.x, start.y]),
            is_black(view, true),
        )
    };
    let sheet = [255, 255, 255, 255];
    assert_eq!(on(Paper::Slate, sheet, 1.0), (false, true));
    // A faint sheet, a drawing on a transparent page: still a blackboard.
    assert_eq!(on(Paper::Slate, sheet, 0.2), (true, false));
    assert_eq!(on(Paper::Slate, sheet, 0.4), (true, false));
    assert_eq!(on(Paper::Slate, [255, 255, 255, 30], 1.0), (true, false));
    // Half there, it counts; its opacity and its transparency together do not make a half.
    assert_eq!(on(Paper::Slate, sheet, 0.5), (false, true));
    assert_eq!(on(Paper::Slate, [255, 255, 255, 178], 0.7), (true, false));
    // Invisible: as if there were none.
    assert_eq!(on(Paper::White, [0, 0, 0, 255], 0.0), (false, true));
}

/// Kraft paper is not light, though an image as grey as it is: where an image hardly shows, white ink
/// goes by the kraft, and stays white.
#[test]
fn on_kraft_an_image_that_hardly_shows_does_not_change_the_white_ink() {
    let clear = [0, 0, 0, 0];
    let sheet = [255, 255, 255, 255];
    // A drawing in black lines on a transparent page.
    let drawing = |(x, _): (u32, u32)| if x % 10 == 0 { [0, 0, 0, 255] } else { clear };
    let flat = |rgba: [u8; 4]| move |_: (u32, u32)| rgba;
    // Whether something of the image is seen, and whether the ink goes by it.
    for (name, picture, opacity, seen, counts) in [
        ("opacity 0", pixels(flat(sheet)), 0.0, false, false),
        ("faint", pixels(flat(sheet)), 0.3, true, false),
        ("transparent", pixels(flat(clear)), 1.0, false, false),
        ("a drawing", pixels(drawing), 1.0, true, false),
        ("a sheet", pixels(flat(sheet)), 1.0, true, true),
    ] {
        for tool in [Tool::Chalk, Tool::Ballpoint] {
            let n = note(Paper::Kraft, vec![line(tool, Rgba::WHITE)]);
            let n = placed(n, WHOLE_PAGE, 0, opacity);
            let view = NoteView::new(&n, Some(&picture));
            assert_eq!(view.shows_image(), seen, "{name}");
            assert_eq!(view.image_tone().is_some(), counts, "{name}");
            // Chalk is black on the sheet, white ballpoint hides there.
            let black = counts && tool == Tool::Chalk;
            assert_eq!(svg_ink(view, true) == BLACK, black, "{name} {tool:?}");
            // Without the kraft it could not be read; on the sheet it was not there to be read.
            let black = !counts || tool == Tool::Chalk;
            assert_eq!(svg_ink(view, false) == BLACK, black, "{name} {tool:?}");
        }
        // An image described without its pixels is no image either.
        let n = note(Paper::Kraft, vec![line(Tool::Chalk, Rgba::WHITE)]);
        let n = placed(n, WHOLE_PAGE, 0, opacity);
        assert_eq!(NoteView::from(&n).image_tone(), None);
        assert_eq!(svg_ink((&n).into(), true), WHITE);
    }
}

/// An image cropped by the page counts for what is seen of it, whichever way it is turned.
#[test]
fn only_the_part_of_the_image_on_the_page_counts() {
    // White on the left, black on the right.
    let halves = pixels(|(x, _)| {
        let v = if x < 20 { 255 } else { 0 };
        [v, v, v, 255]
    });
    let chalk = || note(Paper::White, vec![line(Tool::Chalk, Rgba::WHITE)]);
    // The whole image: grey, neither light nor dark.
    let n = placed(chalk(), WHOLE_PAGE, 0, 1.0);
    assert_eq!(
        NoteView::new(&n, Some(&halves)).image_tone(),
        Some([128; 3])
    );
    let (width, height) = (WHOLE_PAGE.width, WHOLE_PAGE.height);
    for quarter_turns in 0..4 {
        // Twice as long as the page the way the halves follow each other: one of them is on it. A
        // turn clockwise brings the left side to the top, then to the right, then to the bottom.
        let (light, dark) = match quarter_turns {
            0 => ((0.0, 0.0), (-width, 0.0)),
            1 => ((0.0, 0.0), (0.0, -height)),
            2 => ((-width, 0.0), (0.0, 0.0)),
            _ => ((0.0, -height), (0.0, 0.0)),
        };
        let upright = quarter_turns % 2 == 0;
        for ((x, y), tone, black) in [(light, 255, true), (dark, 0, false)] {
            let rect = ImageRect {
                x,
                y,
                width: if upright { 2.0 * width } else { width },
                height: if upright { height } else { 2.0 * height },
            };
            let n = placed(chalk(), rect, quarter_turns, 1.0);
            let view = NoteView::new(&n, Some(&halves));
            assert_eq!(
                view.image_tone(),
                Some([tone; 3]),
                "{quarter_turns} {rect:?}"
            );
            let expected = if black { BLACK } else { WHITE };
            assert_eq!(svg_ink(view, true), expected, "{quarter_turns} {rect:?}");
            assert_eq!(pdf_ink(view, true), expected, "{quarter_turns} {rect:?}");
        }
    }
}

/// The mean told is that of what is drawn, whatever the image, its placement and the paper.
#[test]
fn the_tone_of_an_image_is_the_mean_of_what_is_drawn() {
    let picture = pixels(|(x, y)| [6 * x as u8, 12 * y as u8, 200, 255 - 3 * x as u8]);
    let rect = |x, y, width, height| ImageRect {
        x,
        y,
        width,
        height,
    };
    for paper in [Paper::White, Paper::Kraft, Paper::Slate] {
        for quarter_turns in 0..4 {
            for (rect, opacity) in [
                (WHOLE_PAGE, 1.0),
                (rect(1000.0, 500.0, 2000.0, 1000.0), 0.9),
                (rect(-1000.0, -600.0, 3000.0, 1600.0), 1.0),
                (rect(2000.0, 1000.0, 6000.0, 4000.0), 1.0),
                (rect(-4000.0, -3000.0, 12_000.0, 9000.0), 0.8),
            ] {
                let n = placed(note(paper, vec![]), rect, quarter_turns, opacity);
                let view = NoteView::new(&n, Some(&picture));
                let options = RenderOptions {
                    scale: SCALE,
                    background: true,
                };
                let drawn = render_note(view, &options).unwrap();
                let mut sums = [0u32; 3];
                let mut count = 0;
                for y in 0..drawn.height {
                    for x in 0..drawn.width {
                        let at = [(x as f32 + 0.5) / SCALE, (y as f32 + 0.5) / SCALE];
                        if rect.contains(at) {
                            let [r, g, b, _] = drawn.pixel(x, y).unwrap();
                            count += 1;
                            for (sum, v) in sums.iter_mut().zip([r, g, b]) {
                                *sum += u32::from(v);
                            }
                        }
                    }
                }
                let tone = view.image_tone().unwrap();
                for (sum, v) in sums.iter().zip(tone) {
                    let mean = sum / count;
                    assert!(
                        mean.abs_diff(u32::from(v)) <= 4,
                        "{paper:?} {quarter_turns} {rect:?}: {mean} drawn, {tone:?} told"
                    );
                }
            }
        }
    }
    // Beside the page: nowhere.
    let n = placed(
        note(Paper::White, vec![]),
        rect(4000.0, 0.0, 500.0, 500.0),
        0,
        1.0,
    );
    let beside = NoteView::new(&n, Some(&picture));
    assert_eq!((beside.shows_image(), beside.image_tone()), (false, None));
}

/// A photo decoded small, only for its colours, has the ones it is drawn with.
#[test]
fn a_photo_decoded_small_has_the_same_tone() {
    let (width, height) = (1600u32, 1200u32);
    let image = Image {
        width,
        height,
        pixels: (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                [
                    (x / 7) as u8,
                    (y / 5) as u8,
                    if x < 800 { 40 } else { 220 },
                    255,
                ]
            })
            .collect(),
    };
    let bytes = ardoise_render::encode_jpeg(&image, 90).unwrap();
    let (full, small) = (
        Picture::decode(bytes.clone()).unwrap(),
        Picture::decode_small(bytes).unwrap(),
    );
    assert_eq!((full.width(), small.width()), (1600, 400));
    for rect in [
        WHOLE_PAGE,
        ImageRect {
            x: -4000.0,
            width: 8000.0,
            ..WHOLE_PAGE
        },
    ] {
        let n = placed(note(Paper::White, vec![]), rect, 0, 1.0);
        let [full, small] =
            [&full, &small].map(|picture| NoteView::new(&n, Some(picture)).image_tone().unwrap());
        assert!(
            full.iter().zip(small).all(|(a, b)| a.abs_diff(b) <= 2),
            "{full:?} {small:?}"
        );
    }
}

/// Typed text and equations go by the centre of their box, on the worksheet or beside it.
#[test]
fn a_text_frame_goes_by_the_centre_of_its_box() {
    let equation = |x: f32| {
        let mut object = PageObject::equation(
            "e",
            0,
            0,
            [x, 5000.0],
            1.0,
            EquationBody {
                latex: "x".into(),
                path: "M0 0L3000 0L3000 1000L0 1000Z".into(),
                color: Rgba::WHITE,
            },
        );
        object.measure();
        object
    };
    let rect = ImageRect::fit(A4_LANDSCAPE, (50, 71), ImageFit::Contain);
    for (x, on_sheet) in [
        (1000.0, false),
        (rect.x - 1400.0, true),
        (rect.x - 1600.0, false),
        (rect.x + 1000.0, true),
    ] {
        let mut n = note(Paper::Slate, vec![]);
        n.objects = vec![equation(x)];
        let (n, picture) = with_worksheet(n, [250, 250, 250, 255], ImageFit::Contain);
        let view = NoteView::new(&n, Some(&picture));
        // White on slate is there to be read: black without the slate. On the sheet it hides.
        let expected = if on_sheet { WHITE } else { BLACK };
        assert_eq!(svg_ink(view, false), expected, "{x}");
        assert_eq!(pdf_ink(view, false), expected, "{x}");
        assert_eq!(svg_ink(view, true), WHITE, "{x}");
    }
}

/// On a page half covered, each highlighted word is darkened or lightened by what is under it.
#[test]
fn the_highlighter_is_blended_for_where_it_starts() {
    let markers = in_both(Tool::Highlighter, Rgba::rgb(255, 230, 46));
    let n = note(Paper::Slate, markers);
    let (n, picture) = with_worksheet(n, [250, 250, 250, 255], ImageFit::Contain);
    let svg = note_to_svg(NoteView::new(&n, Some(&picture)), &SvgOptions::default());
    let blends: Vec<&str> = svg
        .split("mix-blend-mode:")
        .skip(1)
        .map(|rest| rest.split([';', '"']).next().unwrap())
        .collect();
    assert_eq!(blends, ["screen", "multiply"]);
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

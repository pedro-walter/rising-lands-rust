use super::*;

/// The frames of the game's menus and missions, and a larger one.
pub const SIZES: [(usize, usize); 3] = [(640, 480), (800, 600), (1024, 768)];
/// The colours of [`made`]: the plain letters, the red ones, the wall and the stone.
const WHITISH: [u8; 4] = [250, 250, 240, 255];
pub const RED: [u8; 4] = [200, 0, 0, 255];
const WALL_BROWN: [u8; 4] = [90, 60, 40, 255];
const STONE_GREY: [u8; 4] = [100, 100, 100, 255];

/// How wide this made-up font has the glyph `i`, before its size.
fn made_width(i: usize) -> usize {
    match (i + 0x20) as u8 {
        b' ' => 1,
        b'!' | b'\'' | b',' | b'.' | b':' | b'i' | b'l' | b'j' | b'I' | b'|' => 4,
        b'W' | b'M' | b'm' | b'w' => 12,
        b'A'..=b'Z' => 10,
        _ => 7,
    }
}

/// Art that is nobody's: each letter is a full block.
pub fn made() -> Look {
    let image = |w, h, c| Image { w, h, px: vec![c; w * h] };
    let font = |size: usize, c| {
        let glyph = |i| image((made_width(i) * [10, 15, 22][size]).div_ceil(10), [13, 18, 25][size], c);
        (0..FONT_GLYPHS).map(glyph).collect()
    };
    let fonts = [0, 1, 2].map(|size| [font(size, WHITISH), font(size, RED)]);
    let (wall, stone) = (image(PICTURE.0, PICTURE.1, WALL_BROWN), image(170, 48, STONE_GREY));
    Look { art: Some(Art { fonts, wall, stone }) }
}

/// Every way our texts can look: without art, with the made-up one, and with the game's own where it is there.
pub fn looks() -> Vec<Look> {
    let real = std::env::var_os("RL_INSTALL")
        .map(std::path::PathBuf::from)
        .map(|dir| Look::read(|file| std::fs::read(dir.join(file.trim_start_matches("C:\\").replace('\\', "/"))).ok()));
    [Look::default(), made()].into_iter().chain(real.filter(Look::has_art)).collect()
}

/// The empty frame with what `f` draws on it.
pub fn draw(look: &Look, w: usize, h: usize, f: impl FnOnce(&mut Pen)) -> Vec<u8> {
    let mut rgba = vec![0; w * h * 4];
    f(&mut Pen { look, rgba: &mut rgba, w, h });
    rgba
}

pub fn at(rgba: &[u8], w: usize, x: i32, y: i32) -> [u8; 4] {
    rgba[(y as usize * w + x as usize) * 4..][..4].try_into().unwrap()
}

/// Whether a place of a frame has a pixel of this colour.
pub fn holds(rgba: &[u8], w: usize, r: Rect, colour: [u8; 4]) -> bool {
    (r.y..r.y + r.h).any(|y| (r.x..r.x + r.w).any(|x| at(rgba, w, x, y) == colour))
}

/// The game's files, made up: letters of colour 1 (plain) and 2 (red), a wall of 3 and a stone of 4.
mod files {
    use super::*;

    pub fn palette() -> Vec<u8> {
        let mut f = b"LZSS\x01\0\x01\0CMAP".to_vec();
        let mut colours = [[9, 9, 9]; 256];
        for (i, c) in [WHITISH, RED, WALL_BROWN, STONE_GREY].iter().enumerate() {
            colours[i + 1] = [c[0], c[1], c[2]];
        }
        f.extend(colours.concat());
        f.extend(b"FORM\x02\0\0\0\x01\0");
        f
    }

    pub fn picture(w: u16, h: u16, colour: u8) -> Vec<u8> {
        let mut f = b"Pie".to_vec();
        f.extend([w.to_le_bytes(), h.to_le_bytes(), [0, 1]].concat());
        f.extend([200; 768]);
        for _ in 0..(w as usize * h as usize).div_ceil(129) {
            f.extend([0x80, colour]);
        }
        f
    }

    /// `count` sprites as wide as their number says; each has one transparent column at its left.
    pub fn fonts(count: usize) -> Vec<u8> {
        let mut f = (count as u16).to_le_bytes().to_vec();
        for i in 0..count {
            let red = FONT_AT.iter().any(|[_, r]| (*r..r + FONT_GLYPHS).contains(&i));
            let (w, colour) = (2 + (i % 7) as u16, if red { 2 } else { 1 });
            let mut data = vec![1, (256 - (w as i32 - 1)) as u8];
            data.extend(vec![colour; w as usize - 1]);
            f.extend([w.to_le_bytes(), 1u16.to_le_bytes()].concat());
            f.extend((data.len() as u32).to_le_bytes());
            f.extend(data);
        }
        f
    }

    pub fn read(name: &str) -> Option<Vec<u8>> {
        Some(match name {
            FONTS => fonts(2877),
            WALL => picture(800, 600, 3),
            STONE => picture(800, 600, 4),
            PALETTE => palette(),
            _ => return None,
        })
    }
}

#[test]
fn the_art_is_read_from_the_games_files() {
    let look = Look::read(files::read);
    let art = look.art.as_ref().unwrap();
    assert_eq!((art.wall.w, art.wall.h, art.wall.px[0]), (800, 600, WALL_BROWN), "by the loading picture's palette");
    assert_eq!((art.stone.w, art.stone.h, art.stone.px[5]), (170, 48, STONE_GREY));
    // The letter A of each font is the sprite 0x21 after its first.
    for (face, ink, first) in [
        (Face::Entry, Ink::Plain, 1533),
        (Face::Note, Ink::Chosen, 1757),
        (Face::Head, Ink::Dim, 1981),
        (Face::Head, Ink::Chosen, 2205),
        (Face::Title, Ink::Plain, 2429),
        (Face::Title, Ink::Chosen, 2653),
    ] {
        let a = &look.font(face, ink).unwrap().0[0x21];
        assert_eq!(a.w, 2 + (first + 0x21) % 7, "{face:?} {ink:?}");
        assert_eq!(a.px[..2], [[0; 4], if ink == Ink::Chosen { RED } else { WHITISH }]);
    }
}

/// A file that is not there, or is not what it should be: the plain look, and no panic.
#[test]
fn without_a_usable_file_the_look_is_the_plain_one() {
    assert!(!Look::read(|_| None).has_art());
    for broken in [FONTS, WALL, STONE, PALETTE] {
        for bytes in [None, Some(vec![]), Some(b"Pie".to_vec()), Some(vec![0xff; 2000])] {
            let look = Look::read(|n| if n == broken { bytes.clone() } else { files::read(n) });
            assert!(!look.has_art(), "{broken}");
        }
    }
    // Whole files of a mod, with other pictures or fewer sprites in them.
    let with =
        |name: &str, bytes: Vec<u8>| Look::read(|n| if n == name { Some(bytes.clone()) } else { files::read(n) });
    assert!(!with(WALL, files::picture(640, 480, 3)).has_art());
    assert!(!with(STONE, files::picture(320, 20, 4)).has_art());
    assert!(!with(FONTS, files::fonts(2876)).has_art() && with(FONTS, files::fonts(2900)).has_art());
}

#[test]
fn letters_are_found_by_their_code_in_the_code_page() {
    assert_eq!(['!', 'A', 'ç', 'Ã', '\u{20ac}', 'ÿ'].map(glyph_of), [1, 0x21, 0xc7, 0xa3, 0x60, 0xdf].map(Some));
    assert_eq!(glyph_of(' '), None, "a space draws nothing");
    // What the code page has not, and what is no letter.
    assert_eq!(['\u{4e2d}', '\u{1f600}', '\n', '\u{81}'].map(glyph_of), [Some(0x1f); 4]);
    let look = Look::read(files::read);
    let width = |i: usize| 2 + (1533 + i as i32) % 7;
    assert_eq!(look.width("é A", Face::Entry), width(0xc9) + width(SPACE) + width(0x21));
    assert_eq!(look.width("", Face::Title), 0);
    // The 5x7 font: six pixels for each letter, at the face's size.
    let faces = [Face::Title, Face::Head, Face::Entry, Face::Note];
    assert_eq!(faces.map(|f| Look::default().width("Zé", f)), [36, 24, 24, 12]);
}

#[test]
fn text_is_drawn_in_its_ink_and_clipped_to_the_frame() {
    let look = made();
    let px = |ink| at(&draw(&look, 60, 20, |p| p.text(5, 2, "A", Face::Entry, ink)), 60, 6, 6);
    assert_eq!([Ink::Plain, Ink::Chosen, Ink::Dim].map(px), [WHITISH, RED, [180, 180, 172, 255]]);
    // A red letter is followed at the plain one's distance, as in the game.
    let real = Look::read(files::read);
    let rgba = draw(&real, 60, 4, |p| p.text(0, 0, "AA", Face::Entry, Ink::Chosen));
    let step = real.width("A", Face::Entry);
    assert_eq!((at(&rgba, 60, 1, 0), at(&rgba, 60, step + 1, 0)), (RED, RED));
    for look in looks() {
        for (x, y) in [(-30, -8), (50, 15), (900, 900), (-900, 3)] {
            draw(&look, 60, 20, |p| {
                p.text(x, y, "WÃ?", Face::Title, Ink::Plain);
                p.panel(Rect::new(x, y, 40, 30));
                p.carve(Rect::new(x, y, 40, 30));
                p.gauge(x, y, 55, true);
                p.stepper(x, y, "W", Ink::Plain);
            });
        }
    }
    // Without accents and in capitals in the 5x7 font.
    let plain = |t: &str| draw(&Look::default(), 60, 20, |p| p.text(1, 1, t, Face::Entry, Ink::Plain));
    assert!(plain("não") == plain("NAO") && plain("não") != plain("   "));
}

#[test]
fn long_text_gets_smaller_and_then_is_cut() {
    for look in looks() {
        let w = |t: &str, f| look.width(t, f);
        assert_eq!(look.fit("Curta", Face::Head, 440), ("Curta".into(), Face::Head));
        let name = "W".repeat(33);
        let (t, f) = look.fit(&name, Face::Head, w(&name, Face::Note));
        assert_eq!((t.as_str(), look.width(&t, f)), (name.as_str(), w(&name, Face::Note)));
        for max in [300, 40, 3, 0] {
            let (t, f) = look.fit(&"Wi ".repeat(99), Face::Title, max);
            assert!(w(&t, f) <= max && (t.is_empty() || t.ends_with("...")), "{max}: {t}");
        }
    }
}

#[test]
fn lines_are_broken_between_words_and_evenly() {
    let text = "Cima/Baixo escolhem - Enter confirma - Esc volta e mais umas palavras";
    for look in looks() {
        let all = look.width(text, Face::Note);
        assert_eq!(look.wrap(text, Face::Note, all), [text]);
        let two = look.wrap(text, Face::Note, all - 1);
        assert_eq!((two.len(), two.join(" ").as_str()), (2, text));
        let [a, b] = [0, 1].map(|i| look.width(&two[i], Face::Note));
        assert!((a - b).abs() < all / 4, "{two:?}");
        // One word that no line has room for.
        let long = look.wrap(&format!("a {}", "W".repeat(50)), Face::Entry, 200);
        assert!(long.iter().all(|t| look.width(t, Face::Entry) <= 200));
        assert_eq!(long.concat().matches('W').count(), 50);
        assert_eq!(look.wrap("", Face::Entry, 100), [""]);
    }
}

#[test]
fn the_wall_covers_the_frame_or_the_games_list_alone() {
    let look = made();
    for (w, h) in SIZES {
        let whole = draw(&look, w, h, |p| p.wall(false));
        assert!(whole.as_chunks::<4>().0.iter().all(|p| *p == WALL_BROWN));
        let menu = draw(&look, w, h, |p| p.wall(true));
        let corner = if (w, h) == PICTURE { [0; 4] } else { WALL_BROWN };
        assert_eq!((at(&menu, w, 3, 3), at(&menu, w, w as i32 / 2, h as i32 / 2)), (corner, WALL_BROWN));
    }
}

#[test]
fn a_gauge_shows_each_step_of_five() {
    for look in looks() {
        let full = |percent| {
            let rgba = draw(&look, 220, 30, |p| p.gauge(10, 8, percent, false));
            let empty = draw(&look, 220, 30, |p| p.gauge(10, 8, 0, false));
            rgba.as_chunks::<4>().0.iter().zip(empty.as_chunks::<4>().0).filter(|(a, b)| a != b).count()
        };
        let steps: Vec<_> = (0..=20).map(|i| full(i * 5)).collect();
        assert!(steps.is_sorted_by(|a, b| a < b), "{steps:?}");
        assert_eq!(full(200), full(100));
    }
}

/// The strip of a notice is at the top, in the middle, as large as its text; a long one has more lines.
#[test]
fn a_notice_fits_every_frame() {
    let texts = [
        "Regras desta campanha: corrigidas",
        "O anfitrião recusou: versão ou arquivos do jogo diferentes",
        "Clãs do computador: 3 (calculados pelo anfitrião)",
        "Sessão criada - outros jogadores entram com: 192.168.100.200:47624",
        &"palavra ".repeat(300),
        &"W".repeat(500),
    ];
    for (w, h) in SIZES {
        for look in looks() {
            for text in texts {
                let rgba = draw(&look, w, h, |p| p.notice(text));
                let solid = |x: i32, y: i32| at(&rgba, w, x, y)[3] == 255;
                let rows = (0..h as i32).filter(|&y| (0..w as i32).any(|x| solid(x, y)));
                let (top, bottom) = (rows.clone().min().unwrap(), rows.max().unwrap());
                let columns = (0..w as i32).filter(|&x| solid(x, 12));
                let (left, right) = (columns.clone().min().unwrap(), columns.max().unwrap());
                assert!(top == 8 && bottom < 170 && left >= 8 && right < w as i32 - 8, "{text}");
                if look.has_art() {
                    assert!((left - (w as i32 - 1 - right)).abs() <= 1);
                }
            }
        }
    }
}

/// P6-46: the strip of a playback, in every frame and look, beside the game's small map.
#[test]
fn the_strip_of_a_playback_leaves_the_small_map_free() {
    for look in looks() {
        for (w, h) in SIZES {
            let at =
                |percent, help| draw(&look, w, h, |pen| pen.progress("PAUSA", percent, "1:02:03 / 10:20:30", help));
            let some =
                |rgba: &[u8]| (0..w * h).filter(|i| rgba[i * 4 + 3] != 0).map(|i| (i % w, i / w)).collect::<Vec<_>>();
            let (short, long) = (some(&at(0, None)), some(&at(0, Some("Esc: sai"))));
            assert!(long.iter().all(|&(x, y)| x >= SMALL_MAP as usize && x < w && y < 80));
            assert!(short.len() < long.len());
            assert!(at(50, None) != at(0, None) && at(100, None) != at(50, None));
        }
    }
}

#[test]
fn the_box_for_a_text_shows_its_end() {
    for (w, h) in SIZES {
        for look in looks() {
            let shot = |t: &str| draw(&look, w, h, |p| p.text_box("Endereço do anfitrião - Esc cancela", t));
            let long = "1234567890.".repeat(20);
            assert!(shot(&long) != shot(&format!("{long}WWW")), "what is typed shows");
            let edge = (h as i32 / 2 - 60..h as i32 / 2 + 60).any(|y| at(&shot(&long), w, 6, y)[3] == 255);
            assert!(!edge, "it stays in its box");
        }
    }
}

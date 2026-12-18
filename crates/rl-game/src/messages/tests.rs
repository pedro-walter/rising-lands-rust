use super::*;
use crate::port::testing::FlatBackend;

fn put_str(ctx: &mut Ctx, at: u32, s: &str) {
    for (i, b) in s.bytes().chain([0]).enumerate() {
        ctx.wr8(at + i as u32, b);
    }
}

#[test]
fn keys_are_three_or_four_digits() {
    assert_eq!(key(12), "012");
    assert_eq!(key(999), "999");
    assert_eq!(key(1234), "1234");
    assert_eq!(key(12345), "2345");
}

#[test]
fn push_reads_both_texts_and_cuts_at_the_star() {
    let ini = std::env::temp_dir().join(format!("rl-msg-{}.ini", std::process::id()));
    std::fs::write(&ini, "[EVENEMENT]\n012=event\n[TEXTE]\n012=Hello*World\n013=Plain\n").unwrap();
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    put_str(&mut ctx, INI_FILE, ini.file_name().unwrap().to_str().unwrap());
    put_str(&mut ctx, INI_EVENT_SECTION, "EVENEMENT");
    put_str(&mut ctx, INI_TEXT_SECTION, "TEXTE");
    push(&mut ctx, 7, 12);
    let m = Message::at(0);
    assert_eq!((m.kind(&ctx), m.value(&ctx), m.star_at(&ctx), m.timer(&ctx)), (7, 12, 6, MSG_DELAY));
    assert_eq!(ctx.host_cstr(m.addr + TEXT_OFFSET), "Hello");
    assert_eq!(ctx.host_cstr(m.addr + EVENT_TEXT_OFFSET), "event");
    push(&mut ctx, 8, 13);
    let m = Message::at(1);
    assert_eq!((m.star_at(&ctx), ctx.host_cstr(m.addr + TEXT_OFFSET)), (NO_STAR, "Plain".to_string()));
    assert_eq!(MSG_WRITE.get(&ctx), 2);
    assert_eq!(pending(&mut ctx), 1);
    std::fs::remove_file(ini).unwrap();
}

#[test]
fn the_ring_fills_ages_and_drops() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clear(&mut ctx);
    assert_eq!(pending(&mut ctx), 0);
    // Push 255 messages (no INI file: empty texts): the write index meets the read index.
    MSG_WRITE.set(&mut ctx, 255);
    push(&mut ctx, 1, 5);
    assert_eq!((MSG_WRITE.get(&ctx), MSG_FULL.get(&ctx)), (0, 1));
    // A full queue drops pushes.
    push(&mut ctx, 2, 6);
    assert_eq!(Message::at(0).kind(&ctx), 0);
    // Ageing counts the oldest message down; at 0 it is dropped and the flag clears.
    MSG_WRITE.set(&mut ctx, 3);
    Message::at(0).set_timer(&mut ctx, 2);
    age(&mut ctx);
    assert_eq!((MSG_READ.get(&ctx), Message::at(0).timer(&ctx)), (0, 1));
    age(&mut ctx);
    assert_eq!((MSG_READ.get(&ctx), MSG_FULL.get(&ctx)), (1, 0));
    MSG_READ.set(&mut ctx, 255);
    pop(&mut ctx);
    assert_eq!(MSG_READ.get(&ctx), 0);
    MSG_WRITE.set(&mut ctx, 0);
    age(&mut ctx);
    assert_eq!(MSG_READ.get(&ctx), 0, "an empty queue does not age");
}

#[test]
fn the_current_message_is_drawn_unless_it_is_new_or_absent() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::port::testing::sprite_screen(&mut ctx, 0x2f00..0x2f40);
    crate::layout::map::VIEW_W.set(&mut ctx, 20);
    crate::layout::map::VIEW_H.set(&mut ctx, 15);
    use crate::port::testing::SCREEN;
    let drawn = |ctx: &Ctx| -> Vec<(u32, u32, u8)> {
        (0..800 * 600u32).filter_map(|i| Some((i % 800, i / 800, ctx.rd8(SCREEN + i))).filter(|p| p.2 != 0)).collect()
    };
    // An empty queue draws nothing.
    draw_current(&mut ctx);
    assert_eq!(drawn(&ctx), []);
    push(&mut ctx, 1, 0);
    // Just pushed (timer 399): not yet.
    draw_current(&mut ctx);
    assert_eq!(drawn(&ctx), []);
    let m = Message::at(0);
    put_str(&mut ctx, m.addr + TEXT_OFFSET, "Hi*Yo");
    m.set_star_at(&mut ctx, 3);
    m.set_timer(&mut ctx, 10);
    // An event text with a first byte draws its sprite too; the text is drawn, then the part after the star.
    put_str(&mut ctx, m.addr + EVENT_TEXT_OFFSET, "\u{1}");
    draw_current(&mut ctx);
    // The event sprite (0x2f3d at loop phase 0) goes at the left edge, two tiles above the
    // bottom of the view; no font is loaded, so the text adds no pixels.
    assert_eq!(drawn(&ctx), [(0, (15 - 2) << 5, 0x3d)]);
    // Without a star and without an event text: no sprite.
    ctx.wr8(SCREEN + ((15 - 2) << 5) * 800, 0);
    m.set_star_at(&mut ctx, NO_STAR);
    ctx.wr8(m.addr + EVENT_TEXT_OFFSET, 0);
    draw_current(&mut ctx);
    assert_eq!(drawn(&ctx), []);
}

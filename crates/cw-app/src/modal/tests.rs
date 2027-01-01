use super::*;

/// The text with the cursor as `|`, right before the character it is on.
fn split(marked: &str) -> (String, usize) {
    let at = marked.chars().position(|c| c == '|').expect("a cursor");
    (marked.replacen('|', "", 1), at)
}

/// Keys as people write them: `d2w<esc>`.
fn keys(written: &str) -> Vec<Key> {
    let mut all = Vec::new();
    let mut rest = written;
    while let Some(first) = rest.chars().next() {
        if let Some((name, after)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
            let letter = name.chars().last().unwrap();
            let key = match name {
                "esc" => Some(Key::Escape),
                "enter" => Some(Key::Enter),
                "back" => Some(Key::Backspace),
                "down" => Some(Key::Down),
                "lt" => Some(Key::Char('<')),
                _ if name.starts_with("c-") => Some(Key::Ctrl(letter)),
                _ if name.starts_with("a-") => Some(Key::Alt(letter)),
                _ => None,
            };
            if let Some(key) = key {
                all.push(key);
                rest = after;
                continue;
            }
        }
        all.push(Key::Char(first));
        rest = &rest[first.len_utf8()..];
    }
    all
}

/// An editor: what a key does in insert mode is not up to [`Modal`].
struct Editor {
    modal: Modal,
    text: String,
    acts: Vec<Act>,
}

impl Editor {
    fn new(style: Style, marked: &str) -> Self {
        let (text, at) = split(marked);
        let mut modal = Modal::default();
        modal.set_style(style);
        modal.follow(&text, at, at);
        Self { modal, text, acts: Vec::new() }
    }

    fn press(&mut self, written: &str) -> &mut Self {
        for key in keys(written) {
            if self.modal.mode() == Mode::Insert && key != Key::Escape {
                self.modal.type_key(key, &mut self.text);
            } else {
                self.acts.extend(self.modal.key(key, &mut self.text));
            }
        }
        self
    }

    fn shown(&self) -> String {
        let mut text: Vec<char> = self.text.chars().collect();
        text.insert(self.modal.cursor(), '|');
        text.into_iter().collect()
    }
}

fn check(style: Style, table: &[(&str, &str, &str)]) {
    for (before, written, after) in table {
        let mut editor = Editor::new(style, before);
        editor.press(written);
        assert_eq!(editor.shown(), *after, "{written} on {before:?}");
    }
}

/// The sign is that of the language.
#[test]
fn comments_by_the_language() {
    for (text, commented) in [("a = 1;\nb", "// a = 1;\nb"), ("  //a\nb", "  a\nb")] {
        let mut modal = Modal::default();
        modal.set_style(Style::Vim);
        modal.note = Some("// ");
        let mut text = text.to_string();
        modal.follow(&text, 0, 0);
        for key in "gcc".chars() {
            modal.key(Key::Char(key), &mut text);
        }
        assert_eq!(text, commented);
    }
}

#[test]
fn vim_moves() {
    check(Style::Vim, &[
        ("|R1 = 10k", "w", "R1 |= 10k"),
        ("|R1 = 10k", "2w", "R1 = |10k"),
        ("|R1 = 10k", "e", "R|1 = 10k"),
        ("R1 = 10|k", "b", "R1 = |10k"),
        ("U1.OUT| -- a", "B", "|U1.OUT -- a"),
        ("|U1.OUT -- a", "W", "U1.OUT |-- a"),
        ("|abc", "$", "ab|c"),
        ("  a|bc", "^", "  |abc"),
        ("  a|bc", "0", "|  abc"),
        ("|abc", "10l", "ab|c"),
        ("a\nb\n|c", "gg", "|a\nb\nc"),
        ("|a\nb\nc", "G", "a\nb\n|c"),
        ("|a\nb\nc", "2G", "a\n|b\nc"),
        ("abc|d\nx\nabcd", "jj", "abcd\nx\nabc|d"),
        ("|a (b) c", "fb", "a (|b) c"),
        ("|a (b) c", "t)", "a (|b) c"),
        ("|a.b.c", "f.;", "a.b|.c"),
        ("|a.b.c", "f.;,", "a|.b.c"),
        ("|f(a(b)c)", "%", "f(a(b)c|)"),
        ("f(a(b)c|)", "%", "f|(a(b)c)"),
        ("|a\nb\n\nc", "}", "a\nb\n|\nc"),
        ("|a mid b mid", "/mid<enter>n", "a mid b |mid"),
        ("|a mid b mid", "/mid<enter>nn", "a |mid b mid"),
        ("a |mid b mid c", "*", "a mid b |mid c"),
        ("|a\nb", ":2<enter>", "a\n|b"),
    ]);
}

#[test]
fn vim_changes() {
    check(Style::Vim, &[
        ("|R1 = 10k", "dw", "|= 10k"),
        ("R1 = |10k\nR2", "dw", "R1 =| \nR2"),
        ("|R1 = 10k", "d2w", "|10k"),
        ("|R1 = 10k", "cwC1<esc>", "C|1 = 10k"),
        ("a\n|b\nc", "dd", "a\n|c"),
        ("a\n|b", "dd", "|a"),
        ("|a\nb\nc", "2dd", "|c"),
        ("|a\nb", "ddp", "b\n|a"),
        ("a\n|b", "ddP", "|b\na"),
        ("|a\nb", "yyp", "a\n|a\nb"),
        ("|ab cd", "yiwwP", "ab a|bcd"),
        ("|abc", "x", "|bc"),
        ("|abc", "xp", "b|ac"),
        ("ab|c", "x", "a|b"),
        ("a|bc", "D", "|a"),
        ("  a|b\nc", "ccx<esc>", "  |x\nc"),
        ("|a", "ob<esc>", "a\n|b"),
        ("    |a", "ob<esc>", "    a\n    |b"),
        ("|board {\n}", "oplace<esc>", "board {\n    plac|e\n}"),
        ("|a", "Ob<esc>", "|b\na"),
        ("|a", "Ab<esc>", "a|b"),
        ("  |a", "Ib<esc>", "  |ba"),
        ("|a", "ab<esc>", "a|b"),
        ("f(a, |b)", "di(", "f(|)"),
        ("f(a, |b)", "da(", "|f"),
        ("p = \"|a b\"", "ci\"c<esc>", "p = \"|c\""),
        ("a |bc d", "daw", "a |d"),
        ("|ab", "rx", "|xb"),
        ("|ab", "~", "A|b"),
        ("|a\n  b", "J", "a| b"),
        ("|a\nb", ">>", "    |a\nb"),
        ("    |a", "<lt><lt>", "|a"),
        ("|a\nb\nc", ">j", "    |a\n    b\nc"),
        ("|a\nb", "gcc", "|# a\nb"),
        ("|# a\nb", "gcc", "|a\nb"),
        ("a|bc d", "dtd", "a|d"),
        ("a.b|c", "dF.", "a|c"),
        ("|a 1 a\na", ":%s/a/b/g<enter>", "b 1 b\n|b"),
        ("|a 1 a\na", ":s/a/b/<enter>", "|b 1 a\na"),
    ]);
}

#[test]
fn vim_selects() {
    check(Style::Vim, &[
        ("|abcd", "vld", "|cd"),
        ("ab|cd", "vhd", "a|d"),
        ("|a\nb\nc", "Vjd", "|c"),
        ("|abc d", "viwd", "| d"),
        ("|abc d", "vecx<esc>", "|x d"),
        ("|ab cd", "yewviwp", "ab a|b"),
        ("|abc", "vlohd", "|c"),
        ("|abc", "v<esc>x", "|bc"),
        ("|a\nb\nc", "Vj>", "    |a\n    b\nc"),
        ("|abc", "vlU", "|ABc"),
    ]);
}

#[test]
fn vim_undoes_and_repeats() {
    check(Style::Vim, &[
        ("|abc", "xu", "|abc"),
        ("|abc", "xxuu", "|abc"),
        ("|abc", "xxuu<c-r>", "|bc"),
        ("|abc", "ixyz<esc>u", "|abc"),
        ("|abc def", "cwx<esc>uw", "abc |def"),
        ("|a b c", "dw.", "|c"),
        ("|a b c d", "dw..", "|d"),
        ("|a b c d", "dw..uu", "|b c d"),
        ("|a b c d", "dwdwu.u", "|b c d"),
        ("|a b c", "cwx<esc>w.", "x |x c"),
        ("|a\nb", "A;<esc>j.", "a;\nb|;"),
        ("|a\nb\nc", "dd.", "|c"),
        ("|a", "yu", "|a"),
    ]);
}

#[test]
fn helix_selects_then_acts() {
    check(Style::Helix, &[
        ("|R1 = 10k", "wd", "|= 10k"),
        ("|R1 = 10k", "wwd", "R1 |10k"),
        ("|R1 = 10k", "ecC1<esc>", "C1| = 10k"),
        ("|a b c", "vwwd", "|c"),
        ("ab |cd", "bd", "|cd"),
        ("a\n|b\nc", "xd", "a\n|c"),
        ("|a\nb\nc", "xxd", "|c"),
        ("|a\nb", "2xd", "|"),
        ("|a\nb", "xyp", "a\na|\nb"),
        ("|ab cd", "eywwP", "ab a|bcd"),
        ("|abc", "d", "|bc"),
        ("|a\nb", "xcx<esc>", "x|\nb"),
        ("|abc", "%d", "|"),
        ("|a.b.c", "f.d", "|b.c"),
        ("|a.b.c", "t.d", "|.b.c"),
        ("|abc", "glix<esc>", "abx|c"),
        ("a|bc", "ghix<esc>", "x|abc"),
        ("a\nb|", "gg", "|a\nb"),
        ("|a\nb", "ge", "a\n|b"),
        ("|a", "ob<esc>", "a\nb|"),
        ("a (|b) c", "mi(d", "a (|) c"),
        ("a (|b) c", "ma(d", "a | c"),
        ("|abc", "du", "|abc"),
        ("|abc", "duU", "|bc"),
        ("|ab cd", "eyw;eR", "ab a|b"),
        ("|abc", "rx", "|xbc"),
        ("|a\nb", "x>", "    a|\nb"),
        ("|a\nb", "<c-c>", "# |a\nb"),
        ("|a mid", "/mid<enter>d", "a |"),
        ("|a\nb", ":2<enter>", "a\n|b"),
        ("|a\nb", "2G", "a\n|b"),
        ("|ab", "ax<esc>", "ax|b"),
        ("|a\nb", "J", "|a b"),
    ]);
}

#[test]
fn the_programs_commands_are_asked_for() {
    for style in [Style::Vim, Style::Helix] {
        for (written, act) in [
            (":w<enter>", Act::Save),
            (":wa<enter>", Act::SaveAll),
            (":q<enter>", Act::Quit),
            (":fmt<enter>", Act::Format),
            (":e<enter>", Act::Files),
            (":ls<enter>", Act::Buffers),
            ("gd", Act::Definition),
            ("gr", Act::Uses),
        ] {
            let mut editor = Editor::new(style, "|abc");
            editor.press(written);
            assert_eq!(editor.acts, [act], "{written}");
            assert_eq!(editor.shown(), "|abc");
        }
        let mut editor = Editor::new(style, "|abc");
        editor.press(":nonsense<enter>");
        assert!(matches!(&editor.acts[..], [Act::Say(_)]));
    }
}

#[test]
fn helix_picks_files_after_a_space() {
    for (written, act) in [(" f", Act::Files), (" b", Act::Buffers)] {
        let mut editor = Editor::new(Style::Helix, "|abc");
        editor.press(written);
        assert_eq!(editor.acts, [act]);
    }
}

#[test]
fn a_command_that_is_not_finished_can_be_seen_and_left() {
    let mut editor = Editor::new(Style::Vim, "|a b c");
    assert_eq!(editor.press("2d").modal.pending(), "2d");
    editor.press("<esc>w");
    assert_eq!((editor.shown().as_str(), editor.modal.pending().as_str()), ("a |b c", ""));
    assert_eq!(editor.press(":w").modal.pending(), ":w");
    editor.press("<back><back>");
    assert_eq!(editor.modal.pending(), "");
}

/// No key, in any order, may stop the program or leave the text.
#[test]
fn any_keys_are_survived() {
    let letters: Vec<char> = "hjklwbeWBE0^$gGfFtT;,%{}dcyxXsSDCYpPrRJ~vVoOiIaAuU.<>*nN2 mz()\"`µ/:"
        .chars()
        .collect();
    let others = [
        Key::Escape, Key::Escape, Key::Enter, Key::Backspace, Key::Ctrl('d'), Key::Ctrl('u'),
        Key::Ctrl('r'), Key::Ctrl('c'), Key::Alt(';'), Key::Up, Key::End, Key::PageDown,
    ];
    for style in [Style::Vim, Style::Helix] {
        let mut seed = 7_u64;
        for text in ["", "\n", "µ = \"a (b\nR1 -- (a, b)\n\n  c {\n}", "a\n\n"] {
            let mut editor = Editor::new(style, &format!("|{text}"));
            for _ in 0..4000 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let pick = (seed >> 33) as usize % (letters.len() + others.len());
                let key = letters.get(pick).map(|c| Key::Char(*c));
                let key = key.unwrap_or_else(|| others[pick - letters.len()]);
                if editor.modal.mode() == Mode::Insert && key != Key::Escape {
                    continue;
                }
                editor.modal.key(key, &mut editor.text);
                let count = editor.text.chars().count();
                assert!(editor.modal.cursor() <= count, "{key:?}");
                let (from, to) = editor.modal.selection();
                assert!(from <= to && to <= count, "{key:?}");
                if count > 3000 {
                    editor.text = text.to_string();
                    editor.modal.follow(&editor.text, 0, 0);
                }
            }
        }
    }
}

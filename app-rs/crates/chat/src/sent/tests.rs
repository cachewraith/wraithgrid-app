use std::collections::HashMap;

use super::*;

fn plain(s: &str) -> String {
    sent_markdown(s).expect("markdown").plain
}

fn md(s: &str) -> String {
    sent_markdown(s).expect("markdown").markdown
}

#[test]
fn formats_what_was_meant() {
    assert_eq!(
        md("**bold** *it* _it_ ~~no~~ `a_b` [docs](https://a.b/c)"),
        "<strong>bold</strong> <em>it</em> <em>it</em> <del>no</del> `a_b` \
         [docs](<https\\:\\/\\/a\\.b\\/c>)"
    );
    assert_eq!(
        plain("**bold** `a_b` [docs](https://a.b/c)"),
        "bold a_b docs\n"
    );
    assert_eq!(
        md("Do:\n- a\n- b\n  1. c\n\n> q"),
        "Do\\:\n\n- a\n- b\n\n  1. c\n\n> q"
    );
    assert_eq!(md("- [ ] a\n- [x] b"), "- [ ] a\n- [x] b");
    assert_eq!(
        md("| a | b |\n|---|--:|\n| 1 | `x\\|y` |"),
        "| a | b |\n| --- | --: |\n| 1 | `x\\|y` |"
    );
    assert_eq!(md("中文**粗体**中文"), "中文<strong>粗体</strong>中文");
    assert_eq!(md("https://a.b/x_y_z")[..2], *"[h");
}

#[test]
fn code_blocks_are_verbatim() {
    let s = "```rs\nlet a = *b;\n\n  // @src/a.ts `x` <T>\n```";
    assert_eq!(md(s), s);
    assert!(sent_markdown(s).is_some_and(|x| x.wide));
    assert!(sent_markdown("Its answer:\n\n> done").is_some_and(|x| x.wide));
    assert!(sent_markdown("- `a`").is_some_and(|x| !x.wide));
    // Never closed, and with a fence inside.
    assert_eq!(md("```\na"), "```\na\n```");
    assert_eq!(md("````md\n```\na\n```\n````"), "````md\n```\na\n```\n````");
    assert_eq!(md("- a\n  ```\n  b\n  ```"), "- a\n\n  ```\n  b\n  ```");
}

#[test]
fn single_line_breaks_and_indents_stay() {
    assert_eq!(
        md("**a**\nb\n    c\n\td"),
        "<strong>a</strong>\\\nb\\\n&#32;&#32;&#32;&#32;c\\\n&#9;d"
    );
    assert_eq!(plain("**a**\r\nb\n  c"), "a\nb\n  c\n");
    // In a list item and a quote: without what they put before each line.
    assert_eq!(plain("- **a**\n  b\n    c"), "a\nb\n  c\n");
    assert_eq!(plain("x\n\n> **a**\n> b\n>   c"), "x\na\nb\n  c\n");
}

#[test]
fn a_message_without_markdown_is_plain_text() {
    for s in [
        "",
        "hello",
        "look at src/__init__.py and __init__ and foo/__init__",
        "all *.rs and src/* files",
        "**/*.rs or **/*.ts",
        "2**3**4, a*b*c, a * b * c, x=*p*q",
        "def f(*args, **kwargs):",
        "<tags> &amp; <b>x</b> $a$ $$b$$",
        "~/a ~/b ~c~",
        "C:\\_build\\_x\\*.log \\",
        "handlers[name](event) ![x](http://a.b/c.png)",
        "[x]: http",
        "    indented\n        more",
        "Title\n=====\nx\n---\ny\n***",
        "- old\n+ new",
        "+ a\n+ b",
        ">>> print(1)",
        "x = 1\n# a comment\ny = 2",
        "# build it",
        "# issue ##\n## b",
        "#hash #tag",
        "cargo build \\\n  --release",
        "*.log here\nand src/* there",
    ] {
        assert_eq!(sent_markdown(s), None, "{s}");
    }
    assert_eq!(sent_markdown(&"**a** ".repeat(MAX_LEN)), None);
    assert_eq!(sent_markdown("**a** \u{FDD2}0\u{FDD3}"), None);
}

#[test]
fn look_alikes_stay_as_typed_beside_markdown() {
    for s in [
        "src/__init__.py",
        "*.rs and src/*",
        "<div class=\"a\"> &lt; &#32;",
        "C:\\_new\\*.log \\* \\",
        "[a](b) ![i](https://a.b/c.png) [^1]",
        "$5 and $10, a_b_c me@x.co",
        "x = 1\n# comment\n    y = 2\n\tz",
        "--- a/x\n+ new\n- old\n===\n---",
        "a | b",
    ] {
        let got = plain(&format!("{s}\n\n**end**"));
        assert_eq!(got, format!("{}\nend\n", s.trim_end()), "{s}");
    }
}

/// What the chat's Markdown view draws of a tree (gpui-base's `rendered_text`; it parses
/// GitHub's Markdown with maths and tags), and the signs it draws as formatting instead.
#[derive(Default)]
struct Drawn {
    text: String,
    /// Languages, which stand above their code block. Find doesn't look there.
    langs: usize,
    strong: usize,
    em: usize,
    del: usize,
    code: isize,
    blocks: usize,
    items: usize,
    tasks: usize,
    quotes: usize,
    tables: usize,
    urls: String,
}

impl Drawn {
    fn of(sent: &Sent, langs: bool) -> Self {
        let mut view = ParseOptions::gfm();
        view.constructs.math_text = true;
        view.constructs.math_flow = true;
        let root = markdown::to_mdast(&sent.markdown, &view).expect("parses");
        let mut d = Self::default();
        d.add(&root, langs);
        d
    }

    fn add(&mut self, node: &Node, langs: bool) {
        match node {
            Node::Text(t) => self.text.push_str(&t.value),
            Node::InlineCode(c) => {
                self.code += 1;
                self.text.push_str(&c.value);
            }
            Node::Break(_) => self.text.push('\n'),
            Node::Code(c) => {
                assert!(c.meta.is_none(), "{c:?}");
                let src = c.position.as_ref().map_or(0, |p| p.end.line - p.start.line);
                assert!(src > 1, "code by indent: {c:?}");
                self.blocks += 1;
                if let (true, Some(l)) = (langs, &c.lang) {
                    self.langs += 1;
                    self.text.push_str(&format!("{l}\n"));
                }
                self.text.push_str(&format!("{}\n", c.value));
            }
            Node::Html(h) => match h.value.as_str() {
                "<strong>" => self.strong += 1,
                "<em>" => self.em += 1,
                "<del>" => self.del += 1,
                // The chip's code is no code of the message.
                v if v.starts_with("<mark ") => self.code -= 1,
                v => assert!(v.starts_with("</"), "{v}"),
            },
            Node::TableRow(row) => {
                for (i, cell) in row.children.iter().enumerate() {
                    if i > 0 {
                        self.text.push(' ');
                    }
                    self.add(cell, langs);
                }
                self.text.push('\n');
            }
            Node::Root(_)
            | Node::Paragraph(_)
            | Node::List(_)
            | Node::ListItem(_)
            | Node::Blockquote(_)
            | Node::Table(_)
            | Node::TableCell(_)
            | Node::Link(_) => {
                match node {
                    Node::ListItem(i) => {
                        self.items += 1;
                        self.tasks += usize::from(i.checked.is_some());
                    }
                    Node::Blockquote(_) => self.quotes += 1,
                    Node::Table(_) => self.tables += 1,
                    Node::Link(l) => {
                        assert!(l.title.is_none());
                        self.urls.push_str(&l.url);
                    }
                    _ => {}
                }
                for n in node.children().into_iter().flatten() {
                    self.add(n, langs);
                }
                if matches!(node, Node::Paragraph(_)) {
                    self.text.push('\n');
                }
            }
            _ => panic!("{node:?}"),
        }
    }
}

/// Whether all that was typed is drawn: every sign in its order, but for those of the
/// formatting that is drawn, counted.
fn check_drawn(typed: &str) {
    let Some(sent) = sent_markdown(typed) else {
        return;
    };
    let found = Drawn::of(&sent, false).text;
    let show = || format!("{typed}\n--- {typed:?}\n{}", sent.markdown);
    assert_eq!(found, sent.plain, "find: {}", show());

    let d = Drawn::of(&sent, true);
    let mut missing: HashMap<char, usize> = HashMap::new();
    let mut drawn = d.text.chars().filter(|c| !c.is_whitespace()).peekable();
    for c in typed.chars().filter(|c| !c.is_whitespace()) {
        if drawn.next_if_eq(&c).is_none() {
            *missing.entry(c).or_default() += 1;
        }
    }
    let rest: String = drawn.collect();
    assert!(rest.is_empty(), "not typed, or moved: {rest:?}\n{}", show());

    let table = d.tables > 0;
    let link = !d.urls.is_empty();
    let left = |c: char| missing.get(&c).copied().unwrap_or(0);
    let allow = |c: char| -> usize {
        // A link's address, and the escapes in it.
        let in_url = d.urls.matches(c).count();
        in_url
            + match c {
                '~' if d.blocks > 0 => usize::MAX / 2,
                '~' => 4 * d.del,
                '`' if d.blocks > 0 || d.code > 0 => usize::MAX / 2,
                '[' | ']' => d.tasks + typed.matches("](").count() * usize::from(link),
                'x' | 'X' => d.tasks,
                '(' | '<' if link => usize::MAX / 2,
                ')' if link => usize::MAX / 2,
                '.' | ')' | '+' => d.items,
                '0'..='9' => 9 * d.items,
                '>' if link || d.quotes > 0 => usize::MAX / 2,
                '|' | '-' | ':' | '\\' if table => usize::MAX / 2,
                '-' => d.items,
                '\\' if link => usize::MAX / 2,
                '*' | '_' => 4 * d.strong + 2 * d.em + d.items,
                _ => 0,
            }
    };
    for (c, n) in &missing {
        assert!(*n <= allow(*c), "{n} {c:?} lost\n{}", show());
    }
    // All that is no list's sign is a pair's.
    let pairs = 4 * d.strong + 2 * d.em;
    let stars = left('*') + left('_');
    let most = pairs + d.items + d.urls.matches(['*', '_']).count();
    assert!((pairs..=most).contains(&stars), "{}", show());
    let signs = left('-') + left('+') + stars - pairs;
    assert!(table || link || signs <= d.items, "{}", show());
}

const TRICKY: &[&str] = &[
    "Fix **this** in `a.rs`:\n- one @src/a_b.rs\n- two\n  more\n    **x**\n\n```rs\nlet a = 1;\n```\nbye",
    "# T\n## U\ntext <b> $a$ &amp;\n\n1. a\n2. b\n   - c\n\n     d\n4. e",
    "/run **a**\n\n| a | `b\\|c` | \\| |\n|---|:-:|---|\n| 1 | <i> | @x/y |",
    "> **a** b\n>   c\n> - d\n>   e\n\n- [ ] f\n- [x] g\n\n+ h\n- i",
    "see [x *y*](https://a.b/c_d?e=1&f=2) https://q.r/s_t(u) www.z.com. `` ` ``",
    "- ```\n  a\n\n    b\n  ```\n-\n- # h\n1) x\n1. y",
    "***a** b* **a *b* c** ~~x `y`~~\n<div>\n\n    in\n\\*z\\*",
    "**x**\n    foo(a, b)\n        ~~~^~~\nTypeError: bad\n- a",
    "**x**\n\n        ~~~^~~\nTypeError: bad",
    "- **x**\n\n          ~~~^~~\n  TypeError: bad",
    "```this is important\n**foo**\n```rs\nx\n```",
    "```this is important ```\n**foo**",
    "~~~~~~ Results ~~~~~~\n**ok**\n~~~~~~ End ~~~~~~\n```rs\nx\n```",
    "```js title=\"a.js\"\nx\n```\n**b**",
    "```{.python}\nx\n```\n**b**",
    "- run **this**:\n\n      cargo build\n      cargo test",
    "> **x**\n>\n>     return 1\n>\n>   two",
    "- - >     deep **x**\n-\n      after",
    "before **x**\n* * *\nafter\n- - - - -\n\n>\n\n1.\n\n- a\n- - -",
    "# build it\n# issue ##\n**a**\n===\nb\n---\n***\n___",
    "`#wg-mention` #wg-command @a/b **x**",
    "**/*.rs *.ts src/**/*.js **b** 2**3**4",
    "__init__ __init__.py **b** a__b__c _x_",
    "<div class=\"a\">**b**</div> <!-- c --> <br/> <https://a.b> <me@x.co>",
    "&amp; &#32; &lt; **b** &nbsp;",
    "C:\\_new\\*.log **b** \\\\srv\\share \\* C:\\",
    "| a | b |\n|:-:|---|\n| 1 |\n| **x** | \\| `a\\|b` |",
    "| a |\n|---|\n| 1 | 2 | **x** |",
    "- [ ] a\n- [x] **b**\n- [X] c\n- [ ]\n- [y] d",
    "[a][b] [a] **x**\n\n[b]: https://a.b \"t\"\n[^1]: note",
    "[a](https://a.b \"title\") [![i](https://a.b/i.png)](https://a.b/c) [b](c) **x**",
    "**a**\r\n- b\r\n  c\r\n\r\n```\r\nd\r\n```\re",
    "**a**\n\tb\n-\tc\n\n\t\td\n\t- e\n>\tf\n\t> g",
    "**a**\n```rs\nx\n- y",
    "**a** ```\n```\n~~~\n",
    "````md\n```rs\na\n```\n````\n~~~\n```\n~~~",
    "`` a`b `` ``` `` ``` `a` `` ` `` \\`x`y` `**z**`",
    "សួស្តី**ខ្មែរ**សួស្តី 中文**粗体**中文，**注意：**请 👩‍👩‍👧**a**🎉 _中_",
    "/review **x** @a/b\n- @c/d_e.rs\n- `@f/g` **see @h/*i***\n\n```\n@j/k\n```",
    "/review ```a b\n**x**",
    "> - a\n      > b\n\n- > c\n      > d\n  > **e**",
    "> a\nb\n  > c\n>d\n\n>>> print(**1**)",
    "007. bond\n008. **x**\n\n0. a\n\n3) b\n5) c\n\n999999999. d",
    "- old **a**\n+ new\n\n+ x\n\n* a\n- b",
    "$a **b** c$ $$x$$ `$d$`\n$$\ne\n$$",
    "*a **b *c* d** e* ~~a **b** c~~ ~d~ ~~~e~~~ ***f*** ****g****",
    "a\\\n**b**  \nc\u{a0}\n\u{3000}d\u{200b}",
    "---\ntitle: a\n---\n**b**",
    // Found by the generated ones: items after a code block without an end (the parser even
    // panics on another kind of sign there), links in links, a line of signs, `\|` in a path.
    "* ```\n  a\n* b\n*\n* c",
    "1. ```\n-",
    "* ```\n  _\n1. **x**",
    "[https://a.b](https://c.d) [www.](http://)",
    "- - -\n    - y",
    "a||\n-|-\n@.\\|",
    "> [!NOTE]\n> **a**\n\n**Note:** b",
];

#[test]
fn all_that_was_typed_is_drawn() {
    for s in TRICKY {
        check_drawn(s);
        check_drawn(&format!("**x**\n\n{s}"));
    }
}

#[test]
fn all_that_was_typed_is_drawn_whatever_it_is() {
    const PARTS: &[&str] = &[
        "\n",
        "\n",
        "\n",
        "\n\n",
        "\n\n",
        "\n  ",
        "\n    ",
        "\n      ",
        "\n\t",
        "\r\n",
        " ",
        " ",
        " ",
        "  ",
        "\t",
        "- ",
        "* ",
        "+ ",
        "1. ",
        "2) ",
        "07. ",
        "> ",
        ">",
        "- [ ] ",
        "- [x] ",
        "**",
        "**",
        "*",
        "_",
        "__",
        "~~",
        "~",
        "`",
        "`",
        "``",
        "```",
        "```rs\n",
        "\n```\n",
        "~~~",
        "~~~^~~",
        "````",
        "# ",
        "---",
        "===",
        "***",
        "|",
        "| a | b |\n|---|---|\n",
        "| x | y |",
        "\\",
        "\\|",
        "<b>",
        "</b>",
        "<!--",
        "&amp;",
        "&#32;",
        "$",
        "$$",
        "[",
        "](",
        "](https://a.b/c_d)",
        ")",
        "![",
        "[^1]",
        "[x]: y",
        "https://a.b/c*d_e",
        "www.a.b",
        "<https://a.b>",
        "me@x.co",
        "@src/a_b.rs",
        "@*x*",
        "/run ",
        "src/__init__.py",
        "*.rs",
        "C:\\_x\\",
        "a",
        "b",
        "word",
        "two words",
        "ខ្មែរ",
        "中文",
        "，",
        "👩‍👧",
        ".",
        ":",
        "(",
        "0",
        "12",
        "\u{a0}",
    ];
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as usize % n
    };
    let mut drawn = 0;
    for i in 0..6000 {
        let mut s = String::new();
        for _ in 0..2 + next(16) {
            // Every other one is a mix of whole messages, too.
            if i % 2 == 0 && next(8) == 0 {
                s.push_str(TRICKY[next(TRICKY.len())]);
            } else {
                s.push_str(PARTS[next(PARTS.len())]);
            }
        }
        drawn += usize::from(sent_markdown(&s).is_some());
        check_drawn(&s);
    }
    assert!(drawn > 2000, "{drawn}");
}

#[test]
fn deep_nesting_is_plain_text() {
    let run = || {
        let n = MAX_LEN / 2;
        let stairs: String = (0..170)
            .map(|i| format!("{}- a\n", "  ".repeat(i)))
            .collect();
        for s in [
            "> ".repeat(n),
            ">".repeat(2 * n),
            "- ".repeat(n),
            "1. ".repeat(2 * n / 3),
            "- > ".repeat(n / 2),
            "-\t".repeat(n),
            stairs,
            format!("{}x{}", "**a ".repeat(n / 4), " a**".repeat(n / 4)),
            format!("{}x{}", "*a ".repeat(n / 3), " a*".repeat(n / 3)),
        ] {
            assert_eq!(sent_markdown(&s), None, "{}", &s[..20]);
        }
        // No nesting: as long as may be, or deep in a line.
        for s in [
            "- **a**\n".repeat(MAX_LEN / 8),
            "*a ".repeat(n / 3) + "**b**",
            "[".repeat(n) + " **b**",
            "`a".repeat(n / 2) + " **b**",
            "~~~ a b\n".repeat(MAX_ROUNDS) + "**b**",
            format!(
                "{}\n**b**",
                "                                        - x\n".repeat(40)
            ),
        ] {
            assert!(sent_markdown(&s).is_some(), "{}", &s[..20]);
        }
        for sign in ["> ", "- "] {
            let s = sign.repeat(MAX_BOXES) + "a **b**";
            check_drawn(&s);
            assert!(sent_markdown(&s).is_some());
            assert_eq!(sent_markdown(&format!("{sign}{s}")), None);
        }
    };
    // Windows' main thread has 1 MB, and the window is on it already.
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(run)
        .expect("thread")
        .join()
        .expect("no overflow");
}

#[test]
fn indents_in_boxes_stay() {
    assert_eq!(
        plain("- run **this**:\n\n      cargo build\n      cargo test"),
        "run this:\n    cargo build\n    cargo test\n"
    );
    assert_eq!(
        md("> **x**\n>\n>     return 1"),
        "> <strong>x</strong>\n>\n> &#32;&#32;&#32;&#32;return 1"
    );
    assert_eq!(plain("- a\n-\n     b"), "a\n   b\n");
}

#[test]
fn only_a_language_makes_a_code_block() {
    assert_eq!(
        plain("~~~~ Results ~~~~\n**ok**\n```rs\nx\n```"),
        "~~~~ Results ~~~~\nok\nx\n"
    );
    let s = "```js title=x\n**a**\n```";
    assert_eq!(sent_markdown(s), None);
    assert_eq!(plain(&format!("{s}\n**b**")), format!("{s}\nb\n"));
    assert_eq!(md("```c++\na\n```"), "```c++\na\n```");
    assert_eq!(sent_markdown("```\n```"), None);
    assert_eq!(sent_markdown("a\n        ~~~^~~\nTypeError: bad"), None);
}

#[test]
fn numbers_stay_as_typed() {
    assert_eq!(md("1. a\n2. b"), "1. a\n2. b");
    assert_eq!(md("1. a\n1. b"), "1. a\n1. b");
    // Answers to some of the questions; beside each other they'd be renumbered.
    assert_eq!(md("1. yes\n3. no\n4. ok"), "1. yes\n\n3) no\n4) ok");
}

#[test]
fn chips_in_markdown() {
    let path = |p: &str| format!("<mark color=\"{MENTION_TINT}\">`{p}`</mark>");
    assert_eq!(
        md("- see @src/__init__.py now\n- **and @a/b.c**"),
        format!(
            "- see {} now\n- <strong>and {}</strong>",
            path("@src/__init__.py"),
            path("@a/b.c")
        )
    );
    assert_eq!(plain("- see @src/__init__.py"), "see @src/__init__.py\n");
    // Not in code.
    assert_eq!(md("` @a/b `"), "`@a/b`");
    assert_eq!(md("```\n@a/b\n```"), "```\n@a/b\n```");
    let cmd = format!("<mark color=\"{COMMAND_TINT}\">`/review`</mark>");
    assert_eq!(md("/review **x**"), format!("{cmd} <strong>x</strong>"));
    assert_eq!(plain("/review **x**"), "/review x\n");
    assert_eq!(md("/review\n- x"), format!("{cmd}\n\n- x"));
    assert_eq!(plain("/review\n- x"), "/review\nx\n");
}

#[test]
fn typed_text_is_no_tint() {
    let s = md("`#wg-mention` @a/b");
    assert_eq!(s.matches(MENTION_TINT).count(), 1);
    assert!(s.starts_with("`#wg-mention` "));
    assert_eq!(sent_markdown(&format!("`{MENTION_TINT}`")), None);
}

/// The parser panics on it; as plain text it is all there.
#[test]
fn what_the_parser_cannot_take_is_plain_text() {
    assert_eq!(sent_markdown("**a**\n1. ```\n-"), None);
}

#[test]
fn a_chip_stays_in_its_line() {
    // Drawn apart, a text of two lines took the whole width and its chip stood far off.
    let sent = sent_markdown("fix it\nfor @wraithgrid/ now").expect("chips");
    assert_eq!(sent.plain, "fix it\nfor @wraithgrid/ now\n");
    assert_eq!(sent.markdown.matches(MENTION_TINT).count(), 1);
    assert!(!sent.wide);
    let sent = sent_markdown("/review the *.rs files").expect("a command");
    assert_eq!(sent.plain, "/review the *.rs files\n");
    assert_eq!(sent.markdown.matches(COMMAND_TINT).count(), 1);
    assert_eq!(sent_markdown("no chip, no *.rs format"), None);
}

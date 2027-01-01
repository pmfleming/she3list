//! What a file of Rust has in it: its types, its functions, and what they say of
//! themselves.

use std::ops::Range;

use super::{Token, documented, end_of, line, without_tests};

/// What a file has in it, its tests left out.
#[derive(Debug, Default)]
pub struct Outline {
    /// The code. The functions point into it.
    pub code: Vec<Token>,
    /// Its structs and enums.
    pub types: Vec<Type>,
    /// Its functions, those of an `impl` among them.
    pub functions: Vec<Function>,
    /// Every trait that is implemented for a type, with the type.
    pub implemented: Vec<(String, String)>,
}

/// A struct or an enum.
#[derive(Debug)]
pub struct Type {
    pub name: String,
    pub public: bool,
    pub doc: String,
    /// It is one of several. Its fields are these, and have what they hold as their type.
    pub is_enum: bool,
    pub fields: Vec<Field>,
}

/// A field of a struct, or one of an enum.
#[derive(Debug)]
pub struct Field {
    /// A number for one without a name.
    pub name: String,
    pub public: bool,
    pub doc: String,
    pub of: String,
}

/// A function.
#[derive(Debug)]
pub struct Function {
    pub name: String,
    pub public: bool,
    pub doc: String,
    /// The type whose `impl` it is in.
    pub on: Option<String>,
    /// The trait that it belongs to.
    pub by: Option<String>,
    /// What it takes, without `self`.
    pub takes: Vec<(String, String)>,
    /// Where its body is.
    pub body: Range<usize>,
}

/// What stands before a type or a function.
#[derive(Default)]
struct Head {
    doc: Vec<String>,
    public: bool,
}

/// The `impl` that something is in: the type, and the trait if there is one.
#[derive(Default)]
struct Impl {
    on: Option<String>,
    by: Option<String>,
}

impl Outline {
    /// Reads a file.
    pub fn of(code: &str) -> Self {
        let code = without_tests(&documented(code));
        let mut outline = Self::default();
        outline.read(&code, 0..code.len(), &Impl::default());
        outline.code = code;
        outline
    }

    /// The type of this name.
    pub fn named(&self, name: &str) -> Option<&Type> {
        self.types.iter().find(|it| it.name == name)
    }

    /// The body of a function.
    pub fn body(&self, of: &Function) -> &[Token] {
        &self.code[of.body.clone()]
    }

    fn read(&mut self, code: &[Token], within: Range<usize>, place: &Impl) {
        let mut head = Head::default();
        let mut at = within.start;
        while at < within.end {
            let word = match &code[at] {
                Token::Word(word) => word.as_str(),
                Token::Doc(line) => {
                    head.doc.push(line.clone());
                    at += 1;
                    continue;
                }
                // An attribute.
                Token::Mark('#') => {
                    let bracket = end_of(code, at, &['[']);
                    at = end_of(code, bracket + 1, &[]) + 1;
                    continue;
                }
                _ => "",
            };
            at = match word {
                "pub" if code[at + 1] == Token::Mark('(') => end_of(code, at + 2, &[]) + 1,
                "pub" => {
                    head.public = true;
                    at + 1
                }
                "struct" | "enum" => self.a_type(code, at, std::mem::take(&mut head)),
                "fn" => self.a_function(code, at, std::mem::take(&mut head), place),
                "impl" => {
                    head = Head::default();
                    self.an_impl(code, at)
                }
                "const" if code[at + 1].is("fn") => at + 1,
                "const" | "static" | "type" | "use" => {
                    head = Head::default();
                    end_of(code, at, &[';']) + 1
                }
                "trait" | "mod" | "macro_rules" => {
                    head = Head::default();
                    let end = end_of(code, at, &[';', '{']);
                    match code.get(end) {
                        Some(Token::Mark('{')) => end_of(code, end + 1, &[]) + 1,
                        _ => end + 1,
                    }
                }
                _ => at + 1,
            };
        }
    }

    fn an_impl(&mut self, code: &[Token], at: usize) -> usize {
        let begin = end_of(code, at, &['{']);
        let header = &code[at + 1..begin];
        // `gpui::Render` is `Render`, `From<Sign>` is `From`.
        let name = |path: &[Token]| {
            let end = path.iter().position(|it| *it == Token::Mark('<'));
            let end = end.filter(|it| *it > 0).unwrap_or(path.len());
            line(&path[end - 1..end])
        };
        let place = match header.iter().position(|it| it.is("for")) {
            Some(of) => Impl {
                by: Some(name(&header[..of])),
                on: Some(name(&header[of + 1..])),
            },
            None => Impl {
                by: None,
                on: Some(name(header)),
            },
        };
        let end = end_of(code, begin + 1, &[]);
        self.read(code, begin + 1..end, &place);
        self.implemented.extend(place.by.zip(place.on));
        end + 1
    }

    fn a_type(&mut self, code: &[Token], at: usize, head: Head) -> usize {
        let is_enum = code[at].is("enum");
        let begin = end_of(code, at, &['{', '(', ';']);
        let end = match code[begin] {
            Token::Mark(';') => begin,
            _ => end_of(code, begin + 1, &[]),
        };
        let mut fields = Vec::new();
        let mut from = begin + 1;
        while from < end {
            let to = end_of_type(code, from).min(end);
            fields.extend(a_field(&code[from..to], is_enum, fields.len()));
            from = to + 1;
        }
        self.types.push(Type {
            name: line(&code[at + 1..at + 2]),
            public: head.public,
            doc: head.doc.join("\n"),
            is_enum,
            fields,
        });
        end + 1
    }

    fn a_function(&mut self, code: &[Token], at: usize, head: Head, place: &Impl) -> usize {
        let open = end_of(code, at, &['(']);
        let close = end_of(code, open + 1, &[]);
        let mut takes = Vec::new();
        let mut from = open + 1;
        while from < close {
            let to = end_of_type(code, from).min(close);
            if let Some(colon) = (from..to).find(|it| code[*it] == Token::Mark(':')) {
                let name = code[from..colon].iter().filter(|it| !it.is("mut"));
                let name: Vec<Token> = name.cloned().collect();
                takes.push((line(&name), line(&code[colon + 1..to])));
            }
            from = to + 1;
        }
        let begin = end_of(code, close + 1, &['{', ';']);
        let end = match code.get(begin) {
            Some(Token::Mark('{')) => end_of(code, begin + 1, &[]),
            _ => begin,
        };
        self.functions.push(Function {
            name: line(&code[at + 1..at + 2]),
            public: head.public,
            doc: head.doc.join("\n"),
            on: place.on.clone(),
            by: place.by.clone(),
            takes,
            body: begin..end,
        });
        end + 1
    }
}

/// Where a type ends that begins at `from`: at a comma that is in no bracket, those of
/// `<…>` among them.
fn end_of_type(code: &[Token], from: usize) -> usize {
    let mut angles = 0;
    let mut at = from;
    loop {
        let end = end_of(code, at, &[',', '<', '>']);
        match code.get(end) {
            Some(Token::Mark('<')) => angles += 1,
            Some(Token::Mark('>')) if code[end - 1] != Token::Mark('-') => angles -= 1,
            Some(Token::Mark('>')) => {}
            Some(Token::Mark(',')) if angles > 0 => {}
            _ => return end,
        }
        at = end + 1;
    }
}

fn a_field(code: &[Token], of_enum: bool, count: usize) -> Option<Field> {
    let doc: Vec<&str> = code.iter().map_while(Token::doc).collect();
    let mut at = doc.len();
    while code.get(at) == Some(&Token::Mark('#')) {
        at = end_of(code, at + 2, &[]) + 1;
    }
    let mut public = false;
    if code.get(at)?.is("pub") {
        at += 1;
        public = code[at] != Token::Mark('(');
        if !public {
            at = end_of(code, at + 1, &[]) + 1;
        }
    }
    let (name, of) = if of_enum {
        (line(&code[at..at + 1]), &code[at + 1..])
    } else if code.get(at + 1) == Some(&Token::Mark(':')) {
        (line(&code[at..at + 1]), &code[at + 2..])
    } else {
        (count.to_string(), &code[at..])
    };
    Some(Field {
        name,
        public,
        doc: doc.join("\n"),
        of: line(of),
    })
}

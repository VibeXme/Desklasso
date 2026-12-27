/* The part of Markdown people use in a chat. It becomes plain data, never HTML. */

export type Inline =
  | { kind: "text" | "code" | "link" | "mention"; text: string }
  | { kind: "bold" | "italic" | "strike"; parts: Inline[] };
export type Block =
  | { kind: "code"; language: string; text: string }
  | { kind: "quote" | "text"; parts: Inline[] };

const LINK = /https?:\/\/[^\s<>"]*[^\s<>".,;:!?)\]'*_~]/iy;
const PAIRS = [["**", "bold"], ["~~", "strike"], ["*", "italic"], ["_", "italic"]] as const;
const isWord = (letter: string | undefined) => !!letter && /[\p{L}\p{N}]/u.test(letter);

/** `me` is the reader's own name: @me stands out. */
export function inline(text: string, me: string | null = null, depth = 0): Inline[] {
  const parts: Inline[] = [];
  let plain = "";
  const add = (part: Inline) => {
    if (plain) parts.push({ kind: "text", text: plain });
    plain = "";
    parts.push(part);
  };
  let at = 0;
  outer: while (at < text.length) {
    const letter = text[at];
    if (letter === "`") {
      const end = text.indexOf("`", at + 1);
      if (end > at + 1) {
        add({ kind: "code", text: text.slice(at + 1, end) });
        at = end + 1;
        continue;
      }
    }
    if (letter === "h" || letter === "H") {
      LINK.lastIndex = at;
      const link = LINK.exec(text);
      if (link) {
        add({ kind: "link", text: link[0] });
        at += link[0].length;
        continue;
      }
    }
    if (letter === "@" && !isWord(text[at - 1])) {
      const name = [me, "everyone"].find((name) => name && text.slice(at + 1, at + 1 + name.length).toLowerCase() === name.toLowerCase() && !isWord(text[at + 1 + name.length]));
      if (name) {
        add({ kind: "mention", text: text.slice(at, at + 1 + name.length) });
        at += 1 + name.length;
        continue;
      }
    }
    if (depth < 4) for (const [mark, kind] of PAIRS) {
      if (!text.startsWith(mark, at) || /\s/.test(text[at + mark.length] ?? " ")) continue;
      // snake_case is no italic.
      if (mark === "_" && isWord(text[at - 1])) continue;
      const end = text.indexOf(mark, at + mark.length + 1);
      if (end < 0 || /\s/.test(text[end - 1]) || (mark === "_" && isWord(text[end + 1]))) continue;
      add({ kind, parts: inline(text.slice(at + mark.length, end), me, depth + 1) });
      at = end + mark.length;
      continue outer;
    }
    plain += letter;
    at += 1;
  }
  if (plain) parts.push({ kind: "text", text: plain });
  return parts;
}

export function blocks(text: string, me: string | null = null): Block[] {
  const found: Block[] = [];
  text.split(/```([\s\S]*?)```/).forEach((piece, index) => {
    if (index % 2) {
      const [, language, code] = /^(?:([\w+#-]{1,12})\n)?([\s\S]*)$/.exec(piece)!;
      const body = code.replace(/^\n|\n$/g, "");
      if (body.trim()) found.push({ kind: "code", language: language?.toLowerCase() ?? "", text: body });
      return;
    }
    let kind: "quote" | "text" = "text";
    let lines: string[] = [];
    const close = () => {
      const body = lines.join("\n");
      if (body.trim()) found.push({ kind, parts: inline(body.replace(/^\n+|\n+$/g, ""), me) });
      lines = [];
    };
    for (const line of piece.split("\n")) {
      const next = line.startsWith("> ") ? "quote" : "text";
      if (next !== kind) close();
      kind = next;
      lines.push(next === "quote" ? line.slice(2) : line);
    }
    close();
  });
  return found;
}

export type Token = { kind: "comment" | "string" | "number" | "word" | "plain"; text: string };

const WORDS = new Set(("abstract and as async await bool boolean break case catch char class const continue def default del delete do double elif else end enum except export extends extern "
  + "false final finally float fn for foreach from func function global if impl import in include int interface is lambda let local long loop match mod module mut namespace new nil none not null "
  + "number or override package pass private protected pub public raise readonly ref return select self short static string struct super switch then this throw trait true try type typeof union "
  + "unsafe use using var virtual void when where while with yield echo fi done esac param begin insert update table order by group join").split(" "));
const HASH_COMMENTS = new Set(["py", "python", "sh", "bash", "ps1", "powershell", "rb", "ruby", "yaml", "yml", "toml"]);

/** Colours for the usual languages at once; one good guess instead of a grammar for each. */
export function highlight(code: string, language: string): Token[] {
  const hash = HASH_COMMENTS.has(language) ? "|#[^\\n]*" : "";
  const dashes = language === "sql" || language === "lua" ? "|--[^\\n]*" : "";
  const parts = new RegExp(`(\\/\\/[^\\n]*|\\/\\*[\\s\\S]*?(?:\\*\\/|$)${hash}${dashes})|("(?:\\\\.|[^"\\\\\\n])*"?|'(?:\\\\.|[^'\\\\\\n])*'?|\`(?:\\\\.|[^\`\\\\])*\`?)|(\\b\\d[\\w.]*)|([A-Za-z_]\\w*)|([\\s\\S])`, "g");
  const tokens: Token[] = [];
  for (const [text, comment, string, number, word] of code.matchAll(parts)) {
    const kind = comment !== undefined ? "comment" : string !== undefined ? "string" : number !== undefined ? "number"
      : word !== undefined && WORDS.has(language === "sql" ? word.toLowerCase() : word) ? "word" : "plain";
    const last = tokens[tokens.length - 1];
    if (last?.kind === "plain" && kind === "plain") last.text += text;
    else tokens.push({ kind, text });
  }
  return tokens;
}

/** The text names this reader, or everyone. */
export function mentions(text: string, me: string | null): boolean {
  const named = (parts: Inline[]): boolean => parts.some((part) => part.kind === "mention" || ("parts" in part && named(part.parts)));
  return blocks(text, me).some((block) => block.kind !== "code" && named(block.parts));
}

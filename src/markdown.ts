/** Small offline Markdown renderer for the bundled user manual. No extra packages. */

export interface HelpSection {
  id: string;
  title: string;
  body: string;
}

export function slug(title: string): string {
  return title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

export function splitManual(md: string): HelpSection[] {
  const lines = md.replace(/\r\n/g, "\n").split("\n");
  const sections: HelpSection[] = [];
  let title = "TuneCraft manual";
  let buf: string[] = [];
  const flush = () => {
    const body = buf.join("\n").trim();
    if (body || sections.length === 0) sections.push({ id: slug(title), title, body });
    buf = [];
  };
  for (const line of lines) {
    const h = /^(#{1,2})\s+(.+)$/.exec(line);
    if (h) {
      flush();
      title = h[2].trim();
      continue;
    }
    buf.push(line);
  }
  flush();
  return sections.filter((s) => s.body.length > 0);
}

export function searchManual(sections: HelpSection[], query: string): HelpSection[] {
  const q = query.trim().toLowerCase();
  if (!q) return sections;
  const words = q.split(/\s+/);
  return sections.filter((s) => {
    const hay = (s.title + "\n" + s.body).toLowerCase();
    return words.every((w) => hay.includes(w));
  });
}

function esc(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function inline(s: string): string {
  let t = esc(s);
  t = t.replace(/`([^`]+)`/g, "<code>$1</code>");
  t = t.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  t = t.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_m, label: string, href: string) => {
    const safe = href.startsWith("http://") || href.startsWith("https://") || href.startsWith("#") ? href : "#";
    return `<a href="${esc(safe)}" target="_blank" rel="noreferrer">${label}</a>`;
  });
  return t;
}

export function renderMarkdown(md: string): string {
  const lines = md.replace(/\r\n/g, "\n").split("\n");
  const out: string[] = [];
  let i = 0;
  let para: string[] = [];
  const flushPara = () => {
    if (para.length) {
      out.push("<p>" + inline(para.join(" ")) + "</p>");
      para = [];
    }
  };
  while (i < lines.length) {
    const line = lines[i];
    if (line.startsWith("```")) {
      flushPara();
      const code: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].startsWith("```")) {
        code.push(lines[i]);
        i += 1;
      }
      out.push("<pre><code>" + esc(code.join("\n")) + "</code></pre>");
      i += 1;
      continue;
    }
    if (/^\|/.test(line) && i + 1 < lines.length && /^\|?\s*-/.test(lines[i + 1])) {
      flushPara();
      const rows: string[][] = [];
      while (i < lines.length && /^\|/.test(lines[i])) {
        if (!/^\|?\s*-/.test(lines[i])) {
          rows.push(
            lines[i]
              .replace(/^\|/, "")
              .replace(/\|$/, "")
              .split("|")
              .map((c) => c.trim()),
          );
        }
        i += 1;
      }
      if (rows.length) {
        const head = rows[0].map((c) => "<th>" + inline(c) + "</th>").join("");
        const body = rows
          .slice(1)
          .map((r) => "<tr>" + r.map((c) => "<td>" + inline(c) + "</td>").join("") + "</tr>")
          .join("");
        out.push("<table><thead><tr>" + head + "</tr></thead><tbody>" + body + "</tbody></table>");
      }
      continue;
    }
    const heading = /^(#{1,4})\s+(.+)$/.exec(line);
    if (heading) {
      flushPara();
      const n = heading[1].length;
      out.push(`<h${n} id="${slug(heading[2])}">` + inline(heading[2]) + `</h${n}>`);
      i += 1;
      continue;
    }
    if (/^---+$/.test(line.trim())) {
      flushPara();
      out.push("<hr />");
      i += 1;
      continue;
    }
    if (/^\s*[-*]\s+/.test(line)) {
      flushPara();
      const items: string[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push("<li>" + inline(lines[i].replace(/^\s*[-*]\s+/, "")) + "</li>");
        i += 1;
      }
      out.push("<ul>" + items.join("") + "</ul>");
      continue;
    }
    if (/^\s*\d+\.\s+/.test(line)) {
      flushPara();
      const items: string[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push("<li>" + inline(lines[i].replace(/^\s*\d+\.\s+/, "")) + "</li>");
        i += 1;
      }
      out.push("<ol>" + items.join("") + "</ol>");
      continue;
    }
    if (line.trim() === "") {
      flushPara();
      i += 1;
      continue;
    }
    para.push(line.trim());
    i += 1;
  }
  flushPara();
  return out.join("\n");
}

import assert from "node:assert/strict";
import { describe, it } from "node:test";
import fc from "fast-check";
import { JSDOM } from "jsdom";
import type { ChangeViewMode } from "./changeView";
import { renderPacked } from "./testWebview";

type Paragraph = {
  direction: string;
  alignment: string;
  indent: number;
  size: number;
  mode: ChangeViewMode;
};

const paragraph: fc.Arbitrary<Paragraph> = fc.record({
  direction: fc.constantFrom("rtl", "ltr"),
  alignment: fc.constantFrom("right", "left", "center", "justify"),
  indent: fc.integer({ min: 1, max: 8 }),
  size: fc.integer({ min: 10, max: 56 }),
  mode: fc.constantFrom<ChangeViewMode>("tracked", "clean", "original"),
});

// Check the cascade on the actual Preview stylesheet, including specificity
// when the same inset appears in a table, a heading or a styled paragraph.
function inspect(
  host: Paragraph,
  body: string,
  check: (style: (selector: string) => CSSStyleDeclaration, article: HTMLElement) => void,
) {
  const styles = `text-align: ${host.alignment}; text-indent: ${host.indent}em; font-size: ${host.size}px;
    font-weight: bold; font-style: italic; font-variant: small-caps; line-height: 2; font-family: monospace`;
  const html = `<div class="standard" dir="${host.direction}" style="${styles}">${body}</div>`;
  const { window } = new JSDOM(renderPacked(host.mode, [], html));
  const article = window.document.querySelector<HTMLElement>("article.lyx-live")!;
  try {
    assert.match(window.getComputedStyle(article).maxWidth, /^(none)?$/);
    check(selector => window.getComputedStyle(article.querySelector(selector)!), article);
  } finally {
    window.close();
  }
}

describe("LyX work area layout", () => {
  // DL045, DL050, DL131. A title footnote, a margin note or a private
  // comment keeps its own typesetting when opened in a styled paragraph.
  it("resets inherited host styles inside open notes and footnotes", () => {
    fc.assert(fc.property(paragraph, fc.constantFrom(
      "foot", "foot_intitle", "marginal", "note-note", "note-comment", "note-greyedout",
    ), (host, kind) => {
      const foot = kind.startsWith("foot");
      const content = foot ? `${kind}_inner` : "disclose-body";
      const body = `<details class="disclose ${kind}"><summary>1</summary>
        <span class="${content}"><span class="plain_layout">Text</span></span></details>`;
      inspect(host, body, (style, article) => {
        const details = article.querySelector("details")!;
        assert.match(style("details").textIndent, /^0(px)?$/);
        details.open = true;
        const inner = style(`.${content}`);
        assert.equal(inner.textAlign, "start");
        assert.equal(inner.fontWeight, "normal");
        assert.equal(inner.fontStyle, "normal");
        assert.equal(inner.fontVariant, "normal");
        assert.equal(inner.lineHeight, "1.45");
        const size = foot ? "footnotesize" : kind === "marginal" ? "small" : "normal";
        assert.equal(inner.fontSize, `var(--lyx-size-${size})`);
        assert.equal(style("summary").fontSize, "var(--lyx-size-small)");
        assert.equal(inner.fontFamily, "var(--vscode-font-family)");
        assert.equal(style("details").maxWidth, "100%");
        assert.equal(style("details").verticalAlign, foot ? "baseline" : "top");
        if (foot) assert.equal(style("summary").verticalAlign, "super");
        details.open = false;
        assert.equal(style("summary").fontSize, "var(--lyx-size-small)");
        assert.equal(style("details").verticalAlign, foot ? "super" : "baseline");
      });
    }), { numRuns: 24 });
  });

  it("keeps ordinary note text on the editor background in dark themes", () => {
    const notes = ["note-note", "note-comment", "note-greyedout"].map(kind =>
      `<details open class="disclose note ${kind}"><summary>Note</summary><span class="disclose-body">Text</span></details>`);
    const body = `<details open class="disclose foot"><summary>1</summary><span class="foot_inner">Text</span></details>
      <details open class="disclose foot foot_intitle"><summary>*</summary><span class="foot_intitle_inner">Text</span></details>
      ${notes.join("")}`;
    const { window } = new JSDOM(renderPacked("clean", [], body));
    try {
      for (const theme of ["vscode-dark", "vscode-high-contrast"]) {
        window.document.body.className = theme;
        for (const el of window.document.querySelectorAll("details > span")) {
          assert.equal(window.getComputedStyle(el).background, "var(--vscode-editor-background)", el.className);
        }
      }
    } finally {
      window.close();
    }
  });

  // DL150/151, ad7b7b4. Caption rows and additional body paragraphs
  // expand a float to the column except inside a table cell.
  it("expands multi-row floats outside cells and keeps caption prefixes with their text", () => {
    fc.assert(fc.property(
      paragraph, fc.constantFrom("figure", "table", "algorithm"), fc.integer({ min: 1, max: 4 }),
      fc.boolean(), fc.constantFrom("td", "th", "div"), fc.boolean(),
      (host, kind, rows, caption, container, captionFirst) => {
        const label = caption
          ? '<figcaption><span class="float-caption-prefix">A 123: </span><span>Title</span></figcaption>'
          : "";
        const lines = '<div class="float-body">Note <span class="formula">β</span></div>'.repeat(rows);
        const float = `<details open class="disclose float float-${kind}"><summary>Float</summary>
          <span class="disclose-body"><figure class="float-${kind}">
          ${captionFirst ? label + lines : lines + label}</figure></span></details>`;
        const cell = container !== "div";
        const body = cell ? `<table><tr><${container}>${float}</${container}></tr></table>` : float;
        inspect(host, body, style => {
          const expands = !cell && (rows > 1 || caption);
          assert.equal(style(".float").width, expands ? "auto" : "max-content");
          assert.equal(style(".float").display, expands ? "block" : "inline-block");
          assert.equal(style(".float-body").display, "block");
          assert.equal(style(".disclose-body").width, "auto");
          if (caption) {
            const title = style("figcaption");
            assert.equal(title.display, "flex");
            assert.equal(title.width, "fit-content");
            assert.equal(title.maxWidth, "100%");
            assert.equal(title.marginLeft, "auto");
            assert.equal(title.marginRight, "auto");
            assert.equal(style(".float-caption-prefix").flexShrink, "0");
          }
        });
      },
    ), { numRuns: 24 });
  });

  it("respects full-column boxes and wrap sides while centering generated and external controls", () => {
    fc.assert(fc.property(
      paragraph, fc.boolean(), fc.constantFrom("left", "right"), fc.integer({ min: 1, max: 100 }),
      (host, full, side, percent) => {
        const body = `<details open class="disclose box${full ? " box-full" : ""}"><summary>Box</summary>
          <span class="disclose-body"><div class="Boxed">Text</div></span></details>
          <details open class="disclose wrap wrap-${side}" style="--wrap-width:${percent}%">
          <summary>Wrap</summary><span class="disclose-body">Text</span></details>
          <button class="outline-list">Contents</button>
          <details open class="generated-list"><summary>Index</summary><ol><li>Term</li></ol></details>
          <div class="float-listings"><details class="external-listing"><summary>File</summary></details></div>`;
        inspect(host, body, style => {
          for (const selector of [".box", ".box > .disclose-body"]) {
            const box = style(selector);
            assert.equal(box.width, full ? "100%" : "max-content");
            assert.equal(box.maxWidth, "100%");
            assert.equal(box.boxSizing, "border-box");
          }
          assert.equal(style(".wrap").cssFloat, side);
          assert.equal(style(".wrap").getPropertyValue("--wrap-width"), `${percent}%`);
          assert.match(style(".wrap").width, /^var\(--wrap-width/);
          assert.equal(style(".wrap .disclose-body").width, "100%");
          assert.equal(style(".float-listings").width, "auto");
          assert.equal(style(".outline-list").display, "block");
          for (const selector of [".outline-list", ".generated-list > summary", ".external-listing > summary"]) {
            assert.equal(style(selector).width, "fit-content");
            assert.equal(style(selector).marginInline, "auto");
          }
        });
      },
    ), { numRuns: 16 });
  });

  // DL047/048, DL145/152.
  it("positions table wrappers on the baseline and separates fills and appendix labels from prose", () => {
    fc.assert(fc.property(
      paragraph, fc.constantFrom("top", "middle", "bottom"), fc.constantFrom("div", "li", "dd", "td"),
      fc.constantFrom("hfill", "dotfill", "leftarrowfill", "rightarrowfill"),
      (host, alignment, tag, kind) => {
        const row = `<${tag} class="row">Before<span class="hfill ${kind}"></span>After</${tag}>`;
        const lines = tag === "td" ? `<table><tr>${row}</tr></table>` : `<blockquote>${row}</blockquote>`;
        const body = `<div class="appendix-frame"><span class="appendix-label">Appendix</span>
          <span class="lyx-tabular lyx-tabular-${alignment}"><table><tr><td>Content</td></tr></table></span>
          ${lines}</div>`;
        inspect(host, body, style => {
          assert.equal(style(".lyx-tabular").display, "inline-block");
          assert.equal(style(".lyx-tabular").verticalAlign, alignment === "middle" ? "middle" : "baseline");
          assert.equal(style(".lyx-tabular > table").display, "table");
          assert.equal(style(".row").display, "flex");
          assert.equal(style(".row").flexWrap, "nowrap");
          assert.equal(style(".hfill").userSelect, "none");
          assert.equal(style(".appendix-label").userSelect, "none");
          const frame = style(".appendix-frame");
          assert.equal(frame.borderLeftStyle, "solid");
          assert.equal(frame.borderRightStyle, "solid");
          assert.equal(frame.borderTopStyle, "solid");
          assert.match(frame.borderBottomStyle, /^(none)?$/);
        });
      },
    ), { numRuns: 16 });
  });
});

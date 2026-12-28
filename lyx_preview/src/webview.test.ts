import fc from "fast-check";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { JSDOM } from "jsdom";
import { ChangeIndex } from "./previewChanges";
import { pageUpdate } from "./previewUpdate";
import { escapeHostText, renderWebviewHtml } from "./webview";
import { parseChangeViewMessage, type AuthorFilter, type ChangeViewMode } from "./changeView";
import type { LiveChangeEntry, LiveRender } from "./previewSession";
import { render, renderPacked } from "./testWebview";

describe("Changes menu", () => {
  const changes: LiveChangeEntry[] = [
    { ordinal: 1, type: "inserted", author: "Alice", ts: "1", anchorId: "change-1", snippet: "ca" },
    { ordinal: 2, type: "deleted", author: "Bob", ts: "2", anchorId: "change-2", snippet: "r" },
    { ordinal: 3, type: "inserted", author: "Alice", ts: "1", anchorId: "change-3", snippet: "t" },
  ];
  const cart = '<div class="standard" data-ref="p"><ins class="change-inserted" id="change-1">ca</ins><del class="change-deleted" id="change-2">r</del><ins class="change-inserted" id="change-3">t</ins></div>';

  function controls(body = cart, entries = changes, filter: AuthorFilter = null, mode: ChangeViewMode = "tracked", page?: number, icons?: LiveRender["icons"]) {
    const messages: any[] = [], scrolled: string[] = [];
    const dom = new JSDOM(renderPacked(mode, entries, body, filter, page, icons), { runScripts: "outside-only" });
    const { window } = dom;
    const doc = window.document;
    window.acquireVsCodeApi = () => ({ postMessage: (message: unknown) => messages.push(structuredClone(message)) });
    window.requestAnimationFrame = (fn: FrameRequestCallback) => { fn(0); return 1; };
    window.HTMLElement.prototype.scrollIntoView = function () { scrolled.push(this.id); };
    window.eval(doc.querySelector("script")!.textContent!);
    const ready = messages[0];
    messages.length = 0;
    const $ = <T extends HTMLElement = HTMLElement>(selector: string) => doc.querySelector<T>(selector)!;
    const tick = (name: string) => $(`input[value="${name}"]`).click();
    const receive = (data: unknown) => window.dispatchEvent(new window.MessageEvent("message", { data }));
    return { window, doc, $, tick, receive, messages, scrolled, ready };
  }

  it("uses prepared disclosures without searching the full document and preserves legacy filtering", () => {
    fc.assert(fc.property(fc.array(fc.constantFrom("ins", "del"), {minLength:1, maxLength:10}),
      fc.array(fc.integer({min:0,max:1}), {minLength:1, maxLength:6}), (tags, clicks) => {
        const authors = ["Alice", "Bob"];
        const by = tags.map((tag,i) => (i%2+1) * (tag === "ins" ? 1 : -1));
        const columns = {authors, by, ts:tags.map(()=>"1"), snippets:tags.map(()=>"Note")};
        const index = (prepared: boolean) => new ChangeIndex(
          prepared ? {...columns, markedDisclosures:true} : columns, message => assert.fail(message),
        );
        function boot(prepared: boolean) {
          let body = "";
          tags.forEach((tag,i) => {
            const type = tag === "ins" ? "inserted" : "deleted";
            const mark = prepared ? ` data-change-kind="${tag}"` : "";
            body = `<${tag} class="change-${type}" id="change-${i+1}"><details class="disclose"${mark}><summary>Note</summary>` +
              `<span>${body}</span></details></${tag}>`;
          });
          const {window} = new JSDOM(renderPacked("tracked", index(prepared), body), {runScripts:"outside-only"});
          const doc = window.document;
          const script = doc.querySelector("script")!.textContent!;
          window.acquireVsCodeApi = () => ({postMessage() {}});
          const queries: string[] = [];
          for (const key of ["querySelector", "querySelectorAll"] as const) {
            const query: (selector: string) => unknown = doc[key].bind(doc);
            Object.defineProperty(doc, key, {value: (s: string) => {
              queries.push(s);
              return query(s);
            }});
          }
          window.eval(script);
          return {window, doc, queries};
        }
        const current = boot(true), legacy = boot(false);
        try {
          assert.deepEqual(current.queries, []);
          assert.equal(legacy.queries.includes("details.disclose"), true);
          assert.equal(legacy.queries.some(q=>q.includes("template")), false);
          for (const i of clicks) {
            for (const {doc} of [current,legacy]) {
              doc.querySelector<HTMLInputElement>(`input[value="${authors[i]}"]`)?.click();
            }
            assert.equal(current.doc.querySelector("article")!.outerHTML, legacy.doc.querySelector("article")!.outerHTML);
          }
        } finally {
          current.window.close();
          legacy.window.close();
        }
      }), {numRuns:24});
  });

  it("preserves compact paragraph owners through text edits, review, selection and splits", async () => {
    await fc.assert(fc.asyncProperty(fc.array(fc.constantFrom("justify","left","center","right",""), {minLength:5,maxLength:16}),
      fc.boolean(), fc.boolean(), fc.boolean(), async (alignments, reverse, hide, damage) => {
        const page = (split: boolean, word:string) => {
          const rows: string[] = [];
          const changes: LiveChangeEntry[] = [];
          function row(align:string, content:string, deleted = false) {
            const cls = "standard" + (deleted ? " change-deleted" : "") + (align ? " lq-"+align : "");
            rows.push(`<div class="${cls}" id="tok-${rows.length+1}">${content}</div>`);
          }
          function mark(text:string, deleted = false) {
            const type = deleted ? "deleted" : "inserted";
            const tag = deleted ? "del" : "ins";
            const ordinal = changes.length+1, anchorId = "change-"+ordinal;
            changes.push({ordinal,anchorId,type,snippet:text,author:"Alice",ts:"1"});
            return `<${tag} class="change-${type} change-author-0" id="${anchorId}">${text}</${tag}>`;
          }
          row(alignments[0],"Heading");
          row(alignments[1],split ? "Accepted" : mark("Old",true) + mark("New"));
          if (split) row("center","More");
          row(alignments[2],mark(word));
          row(alignments[3],mark("Gone",true),true);
          for (let i=4; i<alignments.length; i++) row(alignments[i],"Tail "+i);
          const html = '<article data-lq-dom="owners-1" class="lyx-live">'+rows.join("")+"</article>";
          return {html,changes,diagnostics:[]} as unknown as LiveRender & {changes:LiveChangeEntry[]};
        };
        const old = page(reverse,"First"), typed = page(reverse,"Next"), next = page(!reverse,"Next");
        const selected = hide ? [] : null;
        const ui = controls(old.html,old.changes,selected,"tracked",1);
        const expected = controls(next.html,next.changes,selected,"tracked",3);
        try {
          const edit = pageUpdate(old,typed);
          assert.ok(edit && edit.edits.length === 1);
          ui.receive({type:"refreshText",base:"1",page:"2",...edit});
          assert.deepEqual(ui.messages.at(-1), {type:"ready",page:"2"});
          const update = pageUpdate(typed,next);
          assert.ok(update?.paragraphs);
          const request = {type:"refreshText",base:"2",page:"3",...update,selected};
          const tail = ui.$("article > div:last-child");
          if (damage) {
            tail.dataset.ref = "wrong";
            const html = ui.$("article").outerHTML;
            ui.receive(request);
            assert.deepEqual(ui.messages.at(-1), {type:"repaint",page:"3"});
            assert.equal(ui.$("article").outerHTML,html);
            delete tail.dataset.ref;
          }
          ui.receive(request);
          assert.deepEqual(ui.messages.at(-1), {type:"ready",page:"3"});
          assert.equal(ui.$("article").outerHTML,expected.$("article").outerHTML);
          assert.equal(ui.$("article > div:last-child"),tail);
          assert.equal(tail.hasAttribute("data-ref"),false);
          if (alignments.at(-1)) assert.equal(ui.window.getComputedStyle(tail).textAlign,alignments.at(-1));
          ui.window.getSelection()!.selectAllChildren(tail);
          ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
          assert.ok(ui.messages.some(m=>m.type==="select" && m.id===tail.id && m.selectedText===tail.textContent));
          if (hide) {
            ui.tick("Alice");
            await Promise.resolve();
            ui.$('input[value="Alice"]').blur();
          }
          const change = ui.$("article > div:nth-child(" + (reverse ? 3 : 4) + ") > ins");
          ui.window.getSelection()!.selectAllChildren(change);
          ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
          assert.ok(ui.messages.some(m=>m.type==="select" && m.id===change.id && m.selectedText==="Next"));
        } finally { ui.window.close(); expected.window.close(); }
      }), {numRuns:30});
  });

  it("applies text-only saves atomically and keeps open disclosures, filters and the current page", () => {
    const content = fc.array(fc.constantFrom("中", "😀", "<em>literal</em>", "&#39;", "$&", "&", "é", '"', "'"), {maxLength: 8}).map(xs => xs.join(""));
    fc.assert(fc.property(content, content, fc.boolean(), (first, second, hide) => {
      const ui = controls(
        '<details class="disclose"><summary>Note</summary><div id="tok-1" data-ref="tok-1">First</div></details>' +
        '<ins class="change-inserted" id="change-1" data-ref="change-1">Second</ins>',
        [changes[0]], hide ? [] : null, "tracked", 3);
      try {
        const details = ui.$<HTMLDetailsElement>("details");
        details.open = true;
        const a = ui.$("#tok-1"), b = ui.$("#change-1");
        const edits = [{id:"tok-1", before:"First", after:first}, {id:"change-1", before:"Second", after:second}];
        const request = {type:"refreshText", base:"3", page:"4", edits};
        ui.receive({type:"pending"});
        ui.receive({...request, edits: [edits[0], {...edits[1], before:"Wrong revision"}]});
        assert.deepEqual(ui.messages.at(-1), {type:"repaint", page:"4"});
        assert.equal(a.textContent, "First");
        assert.equal(b.textContent, "Second");
        assert.equal(ui.doc.body.dataset.page, "3");
        ui.receive(request);
        assert.deepEqual(ui.messages.at(-1), {type:"ready", page:"4"});
        assert.equal(ui.doc.body.dataset.page, "4");
        assert.equal(ui.doc.getElementById("lyx-banner"), null);
        assert.equal(a.textContent, first);
        assert.equal(b.textContent, second);
        assert.equal(a.childElementCount + b.childElementCount, 0);
        assert.equal(b.classList.contains("change-unchecked"), hide);
        assert.ok(details.open);
        ui.receive({...request, page:"5"});
        assert.equal(ui.doc.body.dataset.page, "4");
        ui.receive({type:"refreshText", base:"4", page:"6", edits:[], stale:true});
        assert.equal(ui.$("#lyx-banner").className, "banner stale");
        ui.receive({type:"refreshText", base:"6", page:"7", edits:[], warning:"<missing>"});
        assert.equal(ui.$("#lyx-banner").textContent, "<missing>");
        assert.equal(ui.$("#lyx-banner").className, "banner warning");
        ui.$("summary").click();
        ui.$("button[data-mode=clean]").click();
        assert.equal(ui.messages.at(-1).page,"7");
      } finally { ui.window.close(); }
    }), {numRuns: 24});
  });

  it("refreshes mapped graphics and nearby prose atomically without replacing a disclosure", () => {
    const file = fc.array(fc.constantFrom(" ", "é", "字", "'", "&quot;", "#", "%26", "&", "🙂"), {maxLength:8})
      .map(chars => "/art/" + chars.join("") + ".png");
    fc.assert(fc.property(file, file, fc.boolean(), (a, b, same) => {
      const before = a, after = same ? a : b;
      function body(path: string, text: string) {
        return `<details><summary>Figure</summary><div id="tok-1" data-ref="tok-1">${text}<img src="file://render" data-filepath="${escapeHostText(path)}" style="width: 32px" id="tok-2" data-ref="tok-2" data-filename="art" alt="art"> end</div></details>`;
      }
      const page = (html:string) => ({html, diagnostics:[], changes:[]} as unknown as LiveRender);
      const left = body(before, "Old"), right = body(after, "New");
      const edits = pageUpdate(page(left),page(right))?.edits;
      assert.ok(edits);
      assert.equal(edits.length, 2);
      for (const changed of [right.replace("32px","33px"), right.replace('alt="art"', 'alt="bad"'), right.replace("tok-2","tok-4")]) {
        assert.equal(pageUpdate(page(left), page(changed)), undefined);
      }
      const src = "https://mapped.example/" + encodeURIComponent(after);
      const mapped = edits.map(edit => "image" in edit ? {...edit,src} : edit);
      const ui = controls(left, [], null, "tracked", 3);
      try {
        const img = ui.$<HTMLImageElement>("#tok-2");
        const details = ui.$<HTMLDetailsElement>("details");
        details.open = true;
        const request = {type:"refreshText",base:"3",page:"4",edits:mapped};
        img.dataset.filepath = "stale";
        ui.receive(request);
        assert.deepEqual(ui.messages.at(-1),{type:"repaint",page:"4"});
        assert.equal(ui.$("#tok-1").textContent,"Old end");
        assert.equal(img.getAttribute("src"),"file://render");
        img.dataset.filepath = before;
        ui.receive(request);
        assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"4"});
        assert.equal(ui.$("#tok-1").textContent,"New end");
        assert.equal(img.getAttribute("src"),src);
        assert.equal(img.dataset.filepath,after);
        assert.equal(ui.$("#tok-2"),img);
        assert.equal(details.open,true);
      } finally { ui.window.close(); }
    }),{numRuns:30});
  });

  it("patches only changed prose inside the original LyX font runs", () => {
    const value = fc.array(fc.constantFrom("中", "🙂", "<em>", "é", "x", " ", "&amp;", ">", "$&"), {minLength:1, maxLength:6}).map(xs => xs.join(""));
    const run = fc.record({
      tag: fc.constantFrom("strong", "em", "u", "s", "span"),
      before: value, after: value, nested: fc.boolean(),
    });
    fc.assert(fc.property(fc.array(run, {minLength:2, maxLength:12}), fc.boolean(), (runs, tracked) => {
      const id = tracked ? "change-1" : "tok-1";
      const root = tracked ? "ins" : "div";
      const body = (revision: "before"|"after") => {
        const markup = runs.map((r, i) => {
          const words = escapeHostText(r[revision]);
          const styled = r.nested ? `start<span style="color: red">${words}</span>end` : words;
          return `${i}<${r.tag}>${styled}</${r.tag}>${words}`;
        });
        return `<${root} id="${id}" data-ref="${id}">${markup.join("")}</${root}>`;
      };
      const before = body("before"), after = body("after");
      const page = (html: string) => ({html, diagnostics:[], changes:[]} as unknown as LiveRender);
      const edits = pageUpdate(page(before),page(after))?.edits;
      assert.ok(edits);
      assert.equal(pageUpdate(page(before),page(after.replace("</", '<u></u></'))),undefined);
      const ui = controls(before, [], null, "tracked", 5);
      try {
        const original = Array.from(ui.$("#"+id).children);
        const request = {type:"refreshText", base:"5", page:"6", edits};
        if (edits.length) {
          ui.receive({...request, edits:[...edits,{...edits[0],path:[1234]}]});
          assert.deepEqual(ui.messages.at(-1),{type:"repaint",page:"6"});
          assert.equal(ui.doc.body.dataset.page,"5");
        }
        ui.receive(request);
        assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"6"});
        const expected = ui.doc.createElement("template");
        expected.innerHTML = after;
        assert.equal(ui.$("#"+id).outerHTML, expected.content.firstElementChild!.outerHTML);
        assert.ok(original.every((child, i) => child === ui.$("#"+id).children[i]));
      } finally {
        ui.window.close();
      }
    }), {numRuns:24});
  });

  it("edits repeated prose beside links, formulas and disclosures without rebuilding the insets", () => {
    const inset = fc.constantFrom(
      '<a href="#sec-1" class="ref">same</a>',
      '<span class="formula"><math><mrow><mi>x</mi><mspace width="1em"/><mo>+</mo><mi>y</mi></mrow></math></span>',
      '<details class="disclose foot"><summary>1</summary><span>same</span></details>',
      '<span class="specialchar" data-lq-text="LyX">LyX</span>',
      '<kbd title="depth-decrement">Alt+Shift+Left</kbd>',
      '<span class="newline"></span><br>',
      '<code>Inline</code>',
    );
    const part = fc.record({inset, before:fc.boolean(), after:fc.boolean(), nested:fc.boolean()});
    fc.assert(fc.property(fc.array(part,{minLength:1,maxLength:12}),fc.boolean(),(parts, tableCell) => {
      const page = (html:string) => ({html, diagnostics:[], changes:[]} as unknown as LiveRender);
      const body = (fresh:boolean) => {
        const parent = tableCell ? "span" : "div";
        let text = `<${parent} id="tok-73" data-ref="tok-73">`;
        for (const [i,p] of parts.entries()) {
          const left = fresh && p.before ? "字 &amp; &lt;i&gt;"+i : "same";
          const right = fresh && p.after ? "é &quot;🙂&quot;"+i : "same";
          text += p.nested ? `<em>${left}</em>${p.inset}<strong>${right}</strong>` : left + p.inset + right;
        }
        return text + "</"+parent+">";
      };
      const before = body(false), after = body(true);
      const update = pageUpdate(page(before),page(after));
      assert.ok(update && !update.paragraphs);
      const ui = controls(before, [], null, "tracked", 4);
      try {
        const parent = ui.$("#tok-73");
        const children = Array.from(parent.querySelectorAll("*"));
        const data = {type:"refreshText",base:"4",page:"5",...update};
        ui.receive(data);
        assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"5"});
        const expected = ui.doc.createElement("template");
        expected.innerHTML = after;
        assert.ok(parent.isEqualNode(expected.content.firstElementChild));
        assert.deepEqual(Array.from(parent.querySelectorAll("*")),children);
        assert.equal(pageUpdate(page(before),page(after.replace("tok-73","tok-74"))),undefined);
        assert.equal(pageUpdate(page(before),page(after.replace(parts[0].inset, "<a href='x'>x</a>"))),undefined);
      } finally {ui.window.close();}
    }), {numRuns:42});
  });

  it("updates adjacent Standard paragraphs like a full paint when a save splits, joins or styles prose", () => {
    const word = fc.array(fc.constantFrom("«", "😄", "字", "é", " ", "#", "$&", "&lt;", "<img src=x>", "</div>"),
      {minLength:1, maxLength:5}).map(parts => parts.join(""));
    const words = fc.array(word, {minLength:1, maxLength:5});
    const div = (n:number, value:string) =>
      `<div class="standard" id="tok-${n}" data-ref="tok-${n}" style="text-align: justify">${value}</div>`;
    const page = (html:string) => ({html, diagnostics:[], changes:[]} as unknown as LiveRender);
    fc.assert(fc.property(words, words, fc.boolean(), (before, after, reverse) => {
      const prefix = '<details class="disclose"><summary>Note</summary></details>' + div(1,"Start");
      const suffix = '<h2 id="end">End</h2>';
      const plain = before.map((word,i) => div(i+2, escapeHostText(word))).join("");
      const styled = after.map((word,i) => div(i+2, `<em><strong>${escapeHostText(word)}</strong></em>`)).join("");
      function check(left:string, right:string) {
        const old = prefix+left+suffix, next = prefix+right+suffix;
        const update = pageUpdate(page(old),page(next));
        assert.ok(update && "paragraphs" in update, "a local paragraph edit should not reload the page");
        const ui = controls(old, [], null, "tracked", 2);
        try {
          const disclosure = ui.$<HTMLDetailsElement>("details");
          disclosure.open = true;
          const heading = ui.$("#end");
          const request = {type:"refreshText", base:"2", page:"3", ...update};
          const target = ui.$("article div.standard:last-of-type");
          target.dataset.ref = "other";
          ui.receive(request);
          assert.deepEqual(ui.messages.at(-1), {type:"repaint",page:"3"});
          assert.equal(ui.doc.getElementById(target.id), target);
          target.dataset.ref = target.id;
          ui.receive(request);
          assert.deepEqual(ui.messages.at(-1), {type:"ready",page:"3"});
          assert.ok(disclosure.open);
          assert.equal(ui.$("#end"), heading);
          disclosure.open = false;
          const expected = ui.doc.createElement("template");
          expected.innerHTML = next;
          assert.equal(ui.$("article").innerHTML, expected.innerHTML);
          assert.equal(ui.$("article").querySelector("img"), null);
        } finally { ui.window.close(); }
      }
      if (reverse) check(styled, plain);
      else check(plain, styled);
      const longer = plain + div(2+before.length,"tail");
      if (reverse) check(longer, plain);
      else check(plain, longer);
    }), {numRuns:20});
  });

  it("keeps the unchanged tail and its selection targets after a split or merge", () => {
    const div = (n:number, text:string) =>
      `<div class="standard" id="tok-${n}" data-ref="tok-${n}">${text}</div>`;
    const page = (html:string) => ({html, diagnostics:[], changes:[]} as unknown as LiveRender);
    fc.assert(fc.property(fc.integer({min:1,max:120}), fc.integer({min:1,max:6}),
      fc.integer({min:2,max:18}), fc.boolean(), fc.boolean(), (start, added, tail, merge, overlap) => {
        const body = (split:boolean) => {
          const count = split ? added + 1 : 1;
          const prose = Array.from({length:count}, (_,i) => div(start+i, overlap && i === count-1
            ? "Last" : split ? "<strong>new "+i+"</strong>" : "original")).join("");
          const rest = Array.from({length:tail}, (_,i) => div(start+count+i, "Later &amp; "+i)).join("");
          return "<header>Heading</header>" + prose +
            '<details><summary>Keep open</summary></details>' + rest;
        };
        const before = body(merge), after = body(!merge);
        const update = pageUpdate(page(before),page(after));
        assert.ok(update?.paragraphs);
        assert.equal(update.paragraphs.before.length,merge ? added+1 : 1);
        assert.equal(update.paragraphs.after.length,merge ? 1 : added+1);
        const ui = controls(before, [], null, "tracked", 12);
        try {
          const request = {type:"refreshText",base:"12",page:"13",...update};
          const original = ui.$("article").innerHTML;
          const details = ui.$<HTMLDetailsElement>("details");
          const nodes = Array.from(ui.doc.querySelectorAll<HTMLElement>("article div.standard")).slice(-tail);
          const last = nodes.at(-1)!;
          last.dataset.ref = "tok-0";
          ui.receive(request);
          assert.deepEqual(ui.messages.at(-1),{type:"repaint",page:"13"});
          last.dataset.ref = last.id;
          assert.equal(ui.$("article").innerHTML,original);
          if (!merge) {
            const extra = ui.doc.createElement("div");
            extra.id = "tok-"+(start+tail+added);
            ui.doc.body.append(extra);
            ui.receive(request);
            assert.deepEqual(ui.messages.at(-1),{type:"repaint",page:"13"});
            extra.remove();
            assert.equal(ui.$("article").innerHTML,original);
          }

          details.open = true;
          ui.receive(request);
          assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"13"});
          assert.equal(ui.$("details"),details);
          assert.equal(details.open,true);
          for (const [i,node] of nodes.entries()) {
            const id = "tok-"+(start+(merge ? 1 : added+1)+i);
            assert.equal(ui.doc.getElementById(id),node);
            assert.equal(node.dataset.ref,id);
          }
          details.open = false;
          const expected = ui.doc.createElement("template");
          expected.innerHTML = after;
          assert.equal(ui.$("article").innerHTML, expected.innerHTML);
        } finally { ui.window.close(); }
      }), {numRuns:28});
  });

  it("sends just the revised reviewers when thousands of later changes move", () => {
    const names = fc.array(fc.constantFrom("Alice","Bób","字 & <me>"),{minLength:1,maxLength:6});
    fc.assert(fc.property(names,fc.boolean(),fc.integer({min:4100,max:5700}), (added, accepting, count) => {
      function page(edited:boolean) {
        const changes:LiveChangeEntry[] = [];
        const mark = (who:string, text:string) => {
          const ordinal = changes.length+1;
          const id = "change-"+ordinal;
          changes.push({ordinal,anchorId:id,type:"inserted",ts:"1",author:who,snippet:text});
          return `<ins class="change-inserted change-author-0" id="${id}" data-ref="${id}">${text}</ins>`;
        };
        const rows = Array.from({length:count},(_,i) => {
          const text = i === 1 ? (edited ? added.map(name=>mark(name,"New")).join("") : "accepted") :
            mark(i%2 ? "Alice" : "Bób","later");
          return `<div class="standard" id="tok-${i+1}" data-ref="tok-${i+1}">${text}</div>`;
        });
        return {html:rows.join(""),changes,diagnostics:[]} as unknown as LiveRender;
      }
      const old = page(accepting), next = page(!accepting);
      const update = pageUpdate(old,next);
      assert.ok(update?.paragraphs);
      assert.equal(update.reviewers,undefined);
      assert.ok(JSON.stringify(update).length < 2048);
    }),{numRuns:8});
  });

  it("renumbers pending changes and paragraph owners after accepting or restoring a replacement", async () => {
    const markup = (n:number, content:string) =>
      `<div class="standard" id="tok-${n}" data-ref="tok-${n}">${content}</div>`;
    const author = fc.constantFrom("Alice","Bob","Dana & <co>");
    await fc.assert(fc.asyncProperty(fc.array(author,{minLength:1,maxLength:10}),fc.array(author,{minLength:3,maxLength:20}),
      fc.boolean(),fc.boolean(),fc.boolean(),fc.boolean(),async (head,tail,reverse,split,hide,damage) => {
        const saved = (pending:boolean) => {
          const changes: LiveChangeEntry[] = [];
          const mark = (who:string, word:string, deleted=false) => {
            const tag = deleted ? "del" : "ins", type = deleted ? "deleted" : "inserted";
            const ordinal = changes.length+1;
            const id = "change-"+ordinal;
            changes.push({ordinal,ts:"1",author:who,type,anchorId:id,snippet:word});
            const slot = ["Alice","Bob","Dana & <co>","Other"].indexOf(who);
            return `<${tag} class="change-${type} change-author-${slot}" id="${id}" data-ref="${id}">${word}</${tag}>`;
          };
          let n = 0;
          const div = (s:string) => markup(++n,s);
          const rows = head.map((who,i)=>div(mark(who,"First "+i)));
          rows.push(div(pending ? mark("Other","old",true)+mark("Bob","replacement") : "accepted"));
          if (!pending && split) rows.push(div("next"));
          rows.push(...tail.map((who,i)=>div("last "+mark(who,"Word "+i,i%2===0))));
          rows.push(div("Final"));
          return {html:rows.join(""),changes,diagnostics:[]} as unknown as LiveRender & {changes:LiveChangeEntry[]};
        };
        const previous = saved(!reverse), next = saved(reverse);
        const patch = pageUpdate(previous,next);
        assert.ok(patch?.paragraphs);
        assert.ok(patch.paragraphs.before.length <= 2 && patch.paragraphs.after.length <= 2);
        const selected = hide ? ["Alice"] : null;
        const ui = controls(previous.html,previous.changes,selected,"tracked",7);
        const expected = controls(next.html,next.changes,selected,"tracked",8);
        try {
          const request = {type:"refreshText",base:"7",page:"8",...patch,selected};
          const last = ui.$("#change-"+previous.changes.length);
          const first = ui.$("#change-1");
          if (!hide) {
            ui.window.getSelection()!.selectAllChildren(last);
            ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
            assert.ok(ui.messages.some(msg=>msg.type === "changeFocus" && msg.id === last.id));
            ui.messages.length = 0;
          }
          const original = ui.$("article").innerHTML;
          if (damage) {
            const box = ui.$("input[name=author]");
            const anchors = box.dataset.anchors!;
            box.dataset.anchors = "[1,1]";
            ui.receive(request);
            assert.deepEqual(ui.messages.at(-1),{type:"repaint",page:"8"});
            box.dataset.anchors = anchors;
            assert.equal(ui.$("article").innerHTML,original);
            last.dataset.ref = "wrong";
            ui.receive(request);
            assert.deepEqual(ui.messages.at(-1),{type:"repaint",page:"8"});
            last.dataset.ref = last.id;
            assert.equal(ui.$("article").innerHTML,original);
          }
          ui.receive(request);
          assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"8"});
          assert.equal(ui.$("#change-"+next.changes.length),last);
          assert.equal(ui.$("#change-1"),first);
          if (!hide) assert.ok(ui.messages.some(msg=>msg.type === "changeFocus" && msg.id === last.id && msg.page === "8"));
          const check = () => {
            const menu = (live: typeof ui) => Array.from(live.doc.querySelectorAll<HTMLInputElement>("input[name=author]"),
              box=>[box.value,box.checked,box.parentElement?.textContent,box.dataset.anchors]);
            assert.deepEqual(menu(ui),menu(expected));
            assert.equal(ui.$("article").innerHTML,expected.$("article").innerHTML);
          };
          check();
          for (const name of new Set(tail)) {
            for (const view of [ui,expected]) {
              const boxes = view.doc.querySelectorAll<HTMLInputElement>("input[name=author]");
              Array.from(boxes).find(box => box.value === name)!.click();
            }
            // Let the menu restore the active selection before disposing the document.
            await Promise.resolve();
            check();
          }
        } finally {ui.window.close();expected.window.close();}
      }), {numRuns:24});
  });

  it("confirms the visible mode when a click crosses an in-place save", () => {
    const modes = ["tracked","original","clean"] as const;
    fc.assert(fc.property(fc.constantFrom(...modes), fc.integer({min:1,max:2}), (sent, delta) => {
      const ui = controls(cart,changes,null,sent,15);
      try {
        const clicked = modes[(modes.indexOf(sent)+delta)%3];
        ui.$<HTMLButtonElement>(`button[data-mode="${clicked}"]`).click();
        assert.deepEqual(ui.messages.at(-1), {type:"changeView",page:"15",mode:clicked});
        ui.receive({type:"refreshText",base:"15",page:"16",edits:[],mode:sent});
        assert.equal(ui.doc.body.dataset.mode,clicked);
        assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"16",mode:clicked});
        ui.receive({type:"refreshText",base:"16",page:"17",edits:[],mode:clicked});
        assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"17"});
      } finally { ui.window.close(); }
    }), {numRuns:12});
  });

  it("keeps author clicks made while the next checklist is in flight", async () => {
    const author = fc.constantFrom("Alice", "Bob");
    await fc.assert(fc.asyncProperty(fc.array(author,{minLength:1,maxLength:8}),fc.boolean(), fc.boolean(),
      async (clicks, accepting, initiallyAll) => {
        function page(pending: boolean) {
          const changes:LiveChangeEntry[] = [];
          const rows = ["Alice", pending ? "Carol" : "", "Bob", "Alice"].map((name,i) => {
            const id = "tok-"+(i+1);
            const open = `<div class="standard" id="${id}" data-ref="${id}">`;
            if (!name) return open+"accepted</div>";
            const ordinal = changes.length+1;
            const anchorId = "change-"+ordinal;
            changes.push({type:"inserted",ordinal,anchorId,ts:"1",author:name,snippet:"edit"});
            return open+`<ins class="change-inserted change-author-1" id="${anchorId}" data-ref="${anchorId}">edit</ins></div>`;
          });
          return {html:rows.join(""),changes,diagnostics:[]} as unknown as LiveRender & {changes:LiveChangeEntry[]};
        }
        const a = page(accepting), b = page(!accepting);
        const update = pageUpdate(a,b);
        assert.ok(update?.reviewerEdit);
        const selected = initiallyAll ? null : [];
        const ui = controls(a.html,a.changes,selected,"tracked",3);
        try {
          // Simulate the host committing page 4 before the page 3 clicks arrive.
          for (const name of clicks) ui.tick(name);
          const pending = ui.messages.at(-1);
          assert.equal(pending.type,"changeAuthors");
          const expected = pending.authors?.filter((name:string) => b.changes.some(c=>c.author === name)) ?? null;
          ui.receive({type:"refreshText",base:"3",page:"4",...update,selected});
          const fresh = controls(b.html,b.changes,expected,"tracked",4);
          try {
            const state = (view: typeof ui) => [...view.doc.querySelectorAll<HTMLInputElement>("input[name=author]")].map(box=>[box.value,box.checked]);
            assert.deepEqual(state(ui),state(fresh));
            assert.equal(ui.$("article").innerHTML,fresh.$("article").innerHTML);
            assert.deepEqual(ui.messages.at(-2),{type:"changeAuthors",authors:expected,page:"4"});
            assert.deepEqual(ui.messages.at(-1),{type:"ready",page:"4"});
          } finally { fresh.window.close(); }
          await Promise.resolve();
        } finally { ui.window.close(); }
      }), {numRuns:22});
  });

  it("keeps reviewer decorations outside a restyled paragraph untouched", () => {
    fc.assert(fc.property(fc.array(fc.boolean(), {minLength:6, maxLength:40}), fc.boolean(),
      fc.constantFrom("tracked", "original", "clean") as fc.Arbitrary<ChangeViewMode>, (deleted, reverse, mode) => {
        const middle = Math.floor(deleted.length/2);
        const changes: LiveChangeEntry[] = deleted.map((remove, i) => ({
          ordinal:i+1, anchorId:"change-"+(i+1), ts:"1", author:i%3 ? "Alice" : "Bob",
          type:remove ? "deleted" : "inserted", snippet:"word"+i,
        }));
        function page(styled:boolean) {
          const html = changes.map(({ordinal,anchorId:id,type,snippet},i) => {
            const tag = type === "deleted" ? "del" : "ins";
            const cls = type === "deleted" ? "standard change-deleted" : "standard";
            const run = styled && i === middle ? `<strong>${snippet}</strong>` : snippet;
            return `<div class="${cls}" id="tok-${ordinal}" data-ref="tok-${ordinal}">` +
              `<${tag} class="change-${type} change-author-${i%3 ? 0 : 1}" id="${id}" data-ref="${id}">${run}</${tag}></div>`;
          }).join("");
          return {html, changes, diagnostics:[]} as unknown as LiveRender;
        }
        const before = page(reverse), after = page(!reverse);
        const update = pageUpdate(before,after);
        assert.ok(update?.paragraphs);
        const selected = ["Bob"];
        const ui = controls(before.html,changes,selected,mode,11);
        const expected = controls(after.html,changes,selected,mode,12);
        try {
          const observer = new ui.window.MutationObserver(() => {});
          observer.observe(ui.$("article"), {subtree:true, attributes:true});
          ui.receive({type:"refreshText", base:"11", page:"12", ...update, selected});
          assert.deepEqual(ui.messages.at(-1), {type:"ready", page:"12"});
          assert.equal(ui.$("article").innerHTML,expected.$("article").innerHTML);
          const untouched = observer.takeRecords().filter(record => {
            const node = (record.target as Element).closest("div.standard");
            return node && node.id !== "tok-"+(middle+1);
          });
          observer.disconnect();
          assert.equal(untouched.length,0);
          for (const view of [ui,expected]) view.tick("Alice");
          assert.equal(ui.$("article").innerHTML,expected.$("article").innerHTML);
        } finally { ui.window.close(); expected.window.close(); }
      }), {numRuns:24});
  });

  it("reconciles tracked edits, reviewer lists and filters with a fresh page in each view mode", () => {
    const entry = fc.record({
      who: fc.constantFrom("Alice","Bob","Dana & <co>","'\"字"),
      deleted: fc.boolean(),
      emph: fc.boolean(),
    });
    const rows = fc.array(entry, {maxLength:6});
    function saved(items: {who:string; deleted:boolean; emph:boolean}[], revision: number) {
      const changes: LiveChangeEntry[] = [];
      const authors = new Map<string,number>();
      const marks = items.map(({who,deleted,emph},i) => {
        const tag = deleted ? "del" : "ins";
        const type = deleted ? "deleted" : "inserted";
        const id = "change-"+(i+1);
        const text = revision+" <&> "+i;
        if (!authors.has(who)) authors.set(who,authors.size);
        changes.push({ordinal:i+1,ts:"1",author:who,type,anchorId:id,snippet:text});
        const run = emph ? `<em>${escapeHostText(text)}</em>` : escapeHostText(text);
        return `<${tag} class="change-${type} change-author-${authors.get(who)}" id="${id}" data-ref="${id}">${run}</${tag}>`;
      }).join("");
      const deleted = items.length && items.every(item => item.deleted);
      const cls = deleted ? "standard change-deleted" : "standard";
      const html = `<div class="${cls}" id="tok-1" data-ref="tok-1" style="text-align: justify">${marks || "Plain "+revision}</div>`;
      return {html, changes, diagnostics:[]} as unknown as LiveRender & {changes:LiveChangeEntry[]};
    }

    fc.assert(fc.property(rows, rows, fc.boolean(), fc.constantFrom("original","tracked","clean") as fc.Arbitrary<ChangeViewMode>,
      (a,b,all,mode) => {
        const versions = [saved([],0),saved([...a,{who:"Alice",deleted:true,emph:true}],1),saved(b,2),saved([],3)];
        const ui = controls(versions[0].html, [], all ? null : [], mode, 10);
        try {
          const menu = ui.$("#lyx-change-menu");
          const selected: AuthorFilter = all ? null : [];
          for (let i=1; i<versions.length; i++) {
            const view = versions[i], previous = versions[i-1];
            const update = pageUpdate(previous, view);
            assert.ok(update);
            ui.receive({type:"refreshText", base:String(9+i), page:String(10+i), ...update, selected});
            assert.deepEqual(ui.messages.at(-1),{type:"ready",page:String(10+i)});
            assert.equal(ui.$("#lyx-change-menu"),menu);
            const expected = controls(view.html,view.changes,selected,mode,10+i);
            try {
              function snapshot(v:typeof ui) {
                return {
                  content:v.$("article").innerHTML, trigger:v.$("#lyx-change-view").textContent,
                  checklist:v.$("#lyx-authors")?.hidden,
                  boxes:[...v.doc.querySelectorAll<HTMLInputElement>("#lyx-authors input")].map(box =>
                    [box.value, box.parentElement!.textContent, box.checked, box.indeterminate, box.dataset.anchors]),
                };
              }
              assert.deepEqual(snapshot(ui), snapshot(expected));
              if (view.changes.length) {
                for (let step=0; step<2; step++) {
                  for (const v of [ui,expected]) v.$<HTMLInputElement>("input[name=author]").click();
                  assert.deepEqual(snapshot(ui),snapshot(expected));
                  assert.deepEqual(ui.messages.at(-1),expected.messages.at(-1));
                }
              }
            } finally { expected.window.close(); }
          }
        } finally { ui.window.close(); }
      }), {numRuns:20});
  });

  it("treats an insertion across a Description term and its definition as one change", async () => {
    await fc.assert(fc.asyncProperty(fc.boolean(), fc.array(fc.boolean(), { minLength: 1, maxLength: 7 }), async (initial, choices) => {
      const ui = controls('<dl class="description"><dt><ins class="change-inserted" id="change-1" data-ref="change-1">Term</ins></dt>' +
        '<dd><ins class="change-inserted" data-ref="change-1">Definition<details class="disclose"><summary>Box</summary></details></ins></dd>' +
        '<dt><ins class="change-inserted" id="change-3" data-ref="change-3">Term</ins></dt>' +
        '<dd><ins class="change-inserted" id="change-4" data-ref="change-4">Other author</ins></dd></dl>',
        [changes[0], changes[2], { ...changes[0], ordinal: 4, author: "Bob", anchorId: "change-4" }],
        initial ? null : ["Bob"]);
      try {
        const tail = ui.$("dd ins");
        tail.tabIndex = -1;
        const check = (visible: boolean) => {
          for (const element of [ui.$("#change-1"), tail, ui.$("#change-3")]) {
            assert.equal(element.classList.contains("change-unchecked"), !visible);
          }
          assert.equal(ui.$("#change-4").classList.contains("change-unchecked"), false);
          assert.equal(ui.$("details").dataset.changeKind, visible ? "ins" : undefined);
          // Move focus back to the article before selecting. Checkbox
          // focus intentionally suppresses change messages.
          tail.focus();
          ui.messages.length = 0;
          ui.window.getSelection()!.setBaseAndExtent(tail.firstChild!, 0, tail.firstChild!, 3);
          ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
          assert.ok(ui.messages.some(m => m.type === "changeFocus" && m.id === (visible ? "change-1" : null)));
          assert.ok(ui.messages.some(m => m.type === "select" && m.id === "change-1" && m.selectedText === "Def"));
        };
        let visible = initial;
        check(visible);
        for (const next of choices) {
          if (visible !== next) {
            ui.tick("Alice");
            // The controls restore the document selection in a microtask.
            await Promise.resolve();
          }
          visible = next;
          check(visible);
        }
      } finally { ui.window.close(); }
    }), { numRuns: 12 });
  });

  it("keeps unchanged toolbar buttons and repaints for changed image sources", () => {
    fc.assert(fc.property(fc.array(fc.boolean(), {minLength:1,maxLength:45}), fc.nat(), (ids, pick) => {
      const icons = ["data:image/png;base64,aWNvbg==","data:image/svg+xml;base64,PHN2Zy8+"].map(src=>({src}));
      const body = ids.map(which => `<img class="info-icon" data-lq-icon="${Number(which)}"/>`).join("");
      const previous = {html:body, icons, changes:[], diagnostics:[]} as unknown as LiveRender;
      assert.deepEqual(pageUpdate(previous,{...previous, icons:structuredClone(icons)}),{edits:[]});
      assert.equal(pageUpdate(previous,{...previous,icons:icons.slice(1)}),undefined);
      const next = icons.map((icon,n)=>n===pick%2 ? {src:"data:image/png;base64,bmV3"} : icon);
      assert.equal(pageUpdate(previous,{...previous,icons:next}),undefined);
      const ui = controls(body, [], null, "tracked", 1, icons);
      try {
        assert.equal(ui.doc.querySelector("template"), null);
        assert.deepEqual(Array.from(ui.doc.images, img => img.getAttribute("src")),ids.map(id=>icons[Number(id)].src));
      } finally { ui.window.close(); }
    }), {numRuns:14});
  });

  it("restores each toolbar icon from the compact page without changing inline icons", () => {
    const png = "data:image/png;base64,aWNvbg==";
    const svg = "data:image/svg+xml;base64,PHN2Zy8+";
    const sources = [png, svg, "file:///outside", "https://example.invalid/remote.svg"];
    fc.assert(fc.property(fc.array(fc.integer({ min: 0, max: 4 }), { minLength: 1, maxLength: 30 }),
      (ids) => {
        const repeat = ids.map(id => `<img class="info-icon" data-lq-icon="${id}" alt="button-${id}"/>`).join("");
        const ui = controls(`<img class="info-icon" src="${png}"/><details>${repeat}</details>` +
          `<template data-lq-icons>${sources.join("\n")}</template>`);
        try {
          assert.equal(ui.doc.querySelector("template"), null);
          assert.equal(ui.$("img").getAttribute("src"), png);
          const buttons = Array.from(ui.doc.querySelectorAll("details img"));
          assert.deepEqual(buttons.map(b => b.getAttribute("src")), ids.map(id => id < 2 ? sources[id] : null));
          assert.deepEqual(buttons.map(b => b.getAttribute("alt")), ids.map(id => "button-" + id));
          assert.deepEqual(ui.ready, { type: "ready" });
        } finally { ui.window.close(); }
      }), { numRuns: 15 });
  });

  it("keeps the article and open disclosures through pending and error banners", () => {
    fc.assert(fc.property(fc.array(fc.constantFrom("pending","error","stale"), {minLength:2, maxLength:9}),
      fc.string({maxLength:40}), (steps, suffix) => {
        const ui = controls(cart + '<details id="kept" open><summary>Heading</summary>Note</details>');
        try {
          const details = ui.$<HTMLDetailsElement>("#kept");
          const message = "Missing <em>image</em> " + suffix;
          for (const type of steps) {
            ui.receive({type, message});
            assert.equal(ui.$("#kept"), details);
            assert.ok(details.open);
            assert.equal(ui.doc.querySelectorAll("#lyx-banner").length, 1);
            const banner = ui.$("#lyx-banner");
            assert.ok(banner.classList.contains(type));
            if (type === "error") {
              assert.equal(banner.textContent, message);
              assert.equal(banner.childElementCount, 0);
            }
          }
        } finally { ui.window.close(); }
      }), {numRuns: 12});
  });

  it("tags interactions with the page that owns the outline, selection and hidden changes", () => {
    fc.assert(fc.property(fc.integer({min:1, max:0xffff_ffff}), fc.integer({min:1, max:6}), (page, depth) => {
      let nested = '<div id="target">Words</div>';
      for (let i = 1; i <= depth; i++) {
        nested = '<details id="chip-' + i + '" data-ref="token-' + i + '" class="disclose">' +
          '<summary><span>Note</span></summary><div class="disclose-body">' + nested + '</div></details>';
      }
      const ui = controls(cart + nested + '<button data-outline-group="tables">Tables</button>',
        changes, null, "tracked", page);
      try {
        const tagged = (message: object) => ({...message, page:String(page)});
        assert.deepEqual(ui.ready, tagged({type:"ready"}));
        ui.receive({type:"scrollToId", id:"target"});
        assert.deepEqual(ui.scrolled, ["chip-1"]);
        assert.equal(ui.doc.querySelectorAll("details.disclose[open]").length, depth);
        ui.$("#chip-1 summary span").click();
        assert.deepEqual(ui.messages.at(-1), tagged({type:"select", id:"token-1", selectedText:"", multi:false}));
        ui.$("button[data-outline-group]").click();
        assert.deepEqual(ui.messages.at(-1), tagged({type:"openOutlineGroup", group:"tables"}));
        ui.tick("Alice");
        ui.window.dispatchEvent(new ui.window.Event("blur"));
        assert.ok(ui.messages.every(msg => msg.page === String(page)));
      } finally { ui.window.close(); }
    }), {numRuns: 16});
  });

  it("keeps nested changes, pills and paragraph visibility consistent through arbitrary author filters", () => {
    const authorNames = ["A", 'B <&" 🎓', "C"];
    const operations = fc.array(fc.integer({ min: 0, max: 3 }), { minLength: 1, maxLength: 14 });
    fc.assert(fc.property(
      fc.array(fc.integer({ min: 0, max: 2 }), { minLength: 4, maxLength: 4 }),
      fc.subarray(authorNames), operations, (owners, initial, actions) => {
        const body = '<div class="change-deleted" id="outer">' +
          '<del class="change-deleted" id="change-1"><details class="disclose" id="box">' +
          '<summary>Box</summary><div class="change-deleted" id="inner">' +
          '<del class="change-deleted" id="change-2">text</del>' +
          '<del class="change-deleted" id="change-3"><details class="disclose" id="note">' +
          '<summary>Note</summary></details></del></div></details></del></div>' +
          '<ins class="change-inserted" id="custom"><details class="disclose" id="foot">' +
          '<summary>Footnote</summary></details></ins>';
        const entries = owners.map((owner, i): LiveChangeEntry => ({
          type: i === 3 ? "inserted" : "deleted", author: authorNames[owner], ordinal: i + 1,
          anchorId: i === 3 ? "custom" : "change-" + (i + 1), ts: "1", snippet: "text",
        }));
        const ui = controls(body, entries, initial);
        try {
          const names = [...new Set(entries.map(e => e.author))];
          const active = new Set(names.filter(name => initial.includes(name)));
          const check = () => {
            const visible = entries.map(e => active.has(e.author));
            entries.forEach((e, i) => {
              assert.equal(ui.doc.getElementById(e.anchorId)!.classList.contains("change-unchecked"), !visible[i]);
            });
            assert.equal(ui.$("#box").dataset.changeKind, visible[0] ? "del" : undefined);
            assert.equal(ui.$("#note").dataset.changeKind, visible[2] ? "del" : undefined);
            assert.equal(ui.$("#foot").dataset.changeKind, visible[3] ? "ins" : undefined);
            assert.equal(ui.$("#outer").classList.contains("change-hidden-paragraph"), !visible[0]);
            assert.equal(ui.$("#inner").classList.contains("change-hidden-paragraph"),
              !visible[0] || !(visible[1] || visible[2]));
            const all = ui.$<HTMLInputElement>("#lyx-all-authors");
            assert.equal(all.checked, active.size === names.length);
            assert.equal(all.indeterminate, active.size > 0 && active.size < names.length);
          };
          check();
          for (const op of actions) {
            if (op >= names.length) {
              if (active.size === names.length) active.clear();
              else names.forEach(name => active.add(name));
              ui.$("#lyx-all-authors").click();
            } else {
              if (active.has(names[op])) active.delete(names[op]);
              else active.add(names[op]);
              ui.doc.querySelectorAll<HTMLInputElement>("input[name=author]")[op].click();
            }
            check();
            assert.deepEqual(ui.messages.at(-1), {
              type: "changeAuthors", authors: active.size === names.length ? null : names.filter(n => active.has(n)),
            });
          }
        } finally {
          ui.window.close();
        }
      }), { numRuns: 20 });
  });

  it("collects only visible text across styled, changed and generated runs in either direction", () => {
    const kinds = ["heading-number", "layout-label", "abstract_label", "eqno", "float-caption-prefix",
      "change-paragraph-break", "appendix-label", "bibitemlabel", "bibtexlabel"] as const;
    fc.assert(fc.property(
      fc.array(fc.constantFrom(...kinds), { minLength: 1, maxLength: 8 }),
      fc.constantFrom("α", "漢字", "🎓 title", "a b"), fc.boolean(), fc.boolean(),
      fc.constantFrom<ChangeViewMode>("original", "tracked", "clean"),
      (labels, word, back, bob, mode) => {
        const chrome = labels.map(name => '<span class="' + name + '">chrome</span>').join("");
        const ui = controls('<div data-ref="p"><em>~' + word + '</em>' + chrome +
          '<ins class="change-inserted" id="change-1">added</ins>' +
          '<del class="change-deleted" id="change-2">gone</del>' +
          '<span class="specialchar" data-lq-text="\\SpecialChar LyX">LyX</span><b>last~</b></div>',
          changes.slice(0, 2), bob ? ["Bob"] : [], mode);
        try {
          const a = ui.$("em").firstChild!, b = ui.$("b").firstChild!;
          const selection = ui.window.getSelection()!;
          if (back) selection.setBaseAndExtent(b, 4, a, 1);
          else selection.setBaseAndExtent(a, 1, b, 4);
          ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
          const expected = word + (mode === "original" ? "" : "added") +
            (mode === "original" || (mode === "tracked" && bob) ? "gone" : "") + "LyXlast";
          assert.deepEqual(ui.messages.at(-1), { type: "select", id: "p", selectedText: expected, multi: false });
        } finally {
          ui.window.close();
        }
      }), { numRuns: 18 });
  });

  it("uses the LyX spelling for complete SpecialChar selections and clips cross-owner drags to the anchor", () => {
    fc.assert(fc.property(fc.constantFrom("LyX", "LaTeX", "TeX"), fc.boolean(), fc.nat(3), (name, back, index) => {
      const ui = controls('<div data-ref="a"><span class="specialchar" data-lq-text="\\SpecialChar ' +
        name + '">' + name + '</span></div><div data-ref="b"><strong>more</strong> text</div>', []);
      try {
        const a = ui.$(".specialchar").firstChild!, b = ui.$("strong").firstChild!;
        const selection = ui.window.getSelection()!;
        const selected = () => {
          ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
          return ui.messages.at(-1);
        };
        selection.setBaseAndExtent(a, 0, a, name.length);
        assert.deepEqual(selected(), { type: "select", id: "a", selectedText: "\\SpecialChar " + name, multi: false });
        const from = index % (name.length - 1) + 1;
        selection.setBaseAndExtent(a, from, a, name.length);
        assert.equal(selected().selectedText, name.slice(from));
        if (back) selection.setBaseAndExtent(b, 2, a, from);
        else selection.setBaseAndExtent(a, from, b, 2);
        assert.deepEqual(selected(), { type: "select", id: back ? "b" : "a",
          selectedText: back ? "mo" : name.slice(from), multi: true });
        ui.messages.length = 0;
        ui.window.dispatchEvent(new ui.window.Event("blur"));
        assert.deepEqual(ui.messages, [{ type: "changeFocus", id: null }]);
      } finally {
        ui.window.close();
      }
    }), { numRuns: 12 });
  });

  it("reveals the nearest surviving paragraph when navigating to a hidden deletion", () => {
    fc.assert(fc.property(fc.array(fc.boolean(), { minLength: 1, maxLength: 16 }), fc.nat(), (mask, index) => {
      const target = index % mask.length;
      const entries: LiveChangeEntry[] = [];
      const visible = mask.map((v, i) => v && i !== target);
      const body = visible.map((show, i) => {
        if (show) return '<div data-ref="ok" id="p' + i + '">Visible</div>';
        entries.push({ ...changes[1], ordinal: i + 1, anchorId: "change-" + (i + 1) });
        return '<div data-ref="hide" class="change-deleted"><del class="change-deleted" id="change-' +
          (i + 1) + '">Deleted</del></div>';
      }).join("");
      const ui = controls(body, entries, []);
      try {
        const nearest = visible.flatMap((v, i) => v ? [i] : [])
          .sort((a, b) => Math.abs(a - target) - Math.abs(b - target))[0];
        ui.receive({ type: "scrollToId", id: "change-" + (target + 1) });
        assert.deepEqual(ui.scrolled, nearest === undefined ? [] : ["p" + nearest]);
        assert.match(ui.$('[role="status"]').textContent!, /Select Bob/);
      } finally {
        ui.window.close();
      }
    }), { numRuns: 18 });
  });

  it("clips nested range endpoints even when the first or last character is hidden", () => {
    const segments = fc.array(fc.record({
      text: fc.constantFrom("a", "βλ", "漢字", "mix"),
      hidden: fc.boolean(),
    }), { minLength: 1, maxLength: 8 });
    fc.assert(fc.property(segments, fc.nat(), fc.nat(), (parts, left, right) => {
      const ui = controls('<div data-ref="p">' + parts.map(p =>
        '<span class="' + (p.hidden ? "eqno" : "plain") + '"><b>' + p.text + "</b></span>").join("") + "</div>", []);
      try {
        const flattened = parts.flatMap((p, index) =>
          [...p.text].map((char, offset) => ({ index, offset, value: p.hidden ? "" : char })));
        const start = Math.min(left % flattened.length, right % flattened.length);
        const end = Math.max(left % flattened.length, right % flattened.length);
        const a = flattened[start], b = flattened[end], nodes = ui.doc.querySelectorAll("article b");
        ui.window.getSelection()!.setBaseAndExtent(nodes[a.index].firstChild!, a.offset, nodes[b.index].firstChild!, b.offset + 1);
        ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
        assert.equal(ui.messages.at(-1).selectedText, flattened.slice(start, end + 1).map(x => x.value).join(""));
      } finally {
        ui.window.close();
      }
    }), { numRuns: 20 });
  });

  it("dismisses on generated text and empty space without republishing the previous pointer on delayed selectionchange", () => {
    fc.assert(fc.property(fc.constantFrom("heading-number", "eqno", "layout-label", "float-caption-prefix", "appendix-label", "padding"),
      fc.boolean(), (cls, delayed) => {
        const ui = controls('<div data-ref="p"><span class="' + cls + '">1</span><em>selected</em></div>', []);
        try {
          ui.window.Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
          ui.window.getSelection()!.selectAllChildren(ui.$("em"));
          const dispatch = () => ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
          dispatch();
          assert.equal(ui.messages.at(-1).selectedText, "selected");
          ui.$("article span").click();
          if (delayed) ui.window.getSelection()!.selectAllChildren(ui.$("em"));
          dispatch();
          assert.deepEqual(ui.messages.at(-1), { type: "select", id: null });
        } finally {
          ui.window.close();
        }
      }), { numRuns: 10 });
  });

  it("opens the requested Outline group, then reveals the listing selected there", () => {
    const ui = controls('<button type="button" data-outline-group="listings">List of Listings</button><details id="listing-101"><summary>Gauge</summary>Code</details>', []);
    ui.$("article button").click();
    assert.deepEqual(ui.messages, [{ type: "openOutlineGroup", group: "listings" }]);
    ui.receive({ type: "scrollToId", id: "listing-101" });
    assert.equal(ui.$<HTMLDetailsElement>("#listing-101").open, true);
    assert.deepEqual(ui.scrolled, ["listing-101"]);
  });

  it("only shows paragraph marks for selected Tracked authors and keeps them out of prose selections", () => {
    const mark = '<span class="change-paragraph-break">¶</span>';
    const ui = controls(`<div><ins data-ref="change-1" id="change-1" class="change-inserted">ca${mark}</ins><del id="change-2" class="change-deleted">${mark}</del></div>`, changes.slice(0, 2));
    const visible = () => Array.from(ui.doc.querySelectorAll(".change-paragraph-break"),
      el => ui.window.getComputedStyle(el).display !== "none");
    assert.deepEqual(visible(), [true, true]);
    ui.window.getSelection()!.selectAllChildren(ui.$("#change-1"));
    ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
    assert.equal(ui.messages.find(message => message.type === "select")?.selectedText, "ca");
    ui.tick("Alice");
    assert.deepEqual(visible(), [false, true]);
    for (const mode of ["clean", "original"]) {
      ui.receive({ type: "setMode", mode });
      assert.deepEqual(visible(), [false, false]);
    }
    ui.receive({ type: "setMode", mode: "tracked" });
    assert.deepEqual(visible(), [false, true]);
  });

  it("renders each saved cart range for all four author selections", () => {
    const ui = controls();
    const ranges = () => Array.from(ui.doc.querySelectorAll("article ins, article del"), el => {
      const style = ui.window.getComputedStyle(el);
      return style.display === "none" ? "" : `${el.textContent}:${style.textDecoration}`;
    }).filter(Boolean);
    assert.deepEqual(ranges(), ["ca:underline", "r:line-through", "t:underline"]);
    ui.$("#lyx-change-view").click();
    ui.tick("Bob");
    assert.deepEqual(ranges(), ["ca:underline", "t:underline"]);
    assert.equal(ui.$<HTMLInputElement>("#lyx-all-authors").indeterminate, true);
    assert.equal(ui.$("#lyx-change-view").textContent, "Tracked · 1 of 2 authors");
    ui.tick("Alice");
    assert.deepEqual(ranges(), ["ca:none", "t:none"]);
    ui.tick("Bob");
    assert.deepEqual(ranges(), ["ca:none", "r:line-through", "t:none"]);
    ui.$("#lyx-all-authors").click();
    assert.deepEqual(ui.messages.map(m => m.authors), [["Alice"], [], ["Bob"], null]);
    assert.equal(ui.$("#lyx-change-menu").hidden, false);
    ui.$("#lyx-all-authors").click();
    assert.equal(ui.$("#lyx-change-view").textContent, "Tracked · No authors");
  });

  it("keeps nested markup and collapses only fully hidden deleted paragraphs", () => {
    const nested = '<ins id="change-1" class="change-inserted"><details class="disclose" open><summary>Note</summary><span><del id="change-2" class="change-deleted">r</del></span></details></ins>';
    const ui = controls(nested, changes.slice(0, 2), ["Bob"]);
    assert.equal(ui.window.getComputedStyle(ui.$("#change-1")).textDecoration, "none");
    assert.equal(ui.window.getComputedStyle(ui.$("#change-2")).textDecoration, "line-through");
    const reverse = controls('<del id="change-2" class="change-deleted"><ins id="change-1" class="change-inserted">ca</ins></del>', changes.slice(0, 2), ["Alice"]);
    assert.equal(reverse.window.getComputedStyle(reverse.$("#change-2")).display, "none");
    const mixed = controls('<div class="change-deleted"><del id="change-1" class="change-deleted">ca</del><del id="change-2" class="change-deleted">r</del></div>', changes.slice(0, 2).map(e => ({ ...e, type: "deleted" })));
    mixed.tick("Alice");
    assert.equal(mixed.window.getComputedStyle(mixed.$("article div")).display, "block");
    mixed.tick("Bob");
    assert.equal(mixed.window.getComputedStyle(mixed.$("article div")).display, "none");
  });

  it("reveals a hidden row's visible context and tells the reader which author to select", () => {
    const ui = controls('<div id="nearby" data-ref="nearby">Before</div><div class="change-deleted" data-ref="gone"><del class="change-deleted" id="change-2">r</del></div>', changes, ["Alice"]);
    ui.receive({ type: "scrollToId", id: "change-2" });
    assert.deepEqual(ui.scrolled, ["nearby"]);
    assert.match(ui.$('[role="status"]').textContent!, /Select Bob/);
    assert.deepEqual(ui.messages, []);
  });

  it("uses the inner footnote's author, deletion mark and dark surface in an inserted box", () => {
    const body = '<ins class="change-inserted" id="change-1"><details class="disclose" open><summary>Box</summary><span><del class="change-deleted change-author-1" id="change-2"><details class="disclose foot" open><summary>1</summary><span class="foot_inner">Note</span></details></del></span></details></ins>';
    const ui = controls(body, changes.slice(0, 2));
    const summary = ui.$("details.foot > summary");
    assert.equal(ui.window.getComputedStyle(summary).textDecoration, "line-through");
    for (const theme of ["vscode-dark", "vscode-high-contrast"]) {
      ui.doc.body.className = theme;
      assert.equal(ui.window.getComputedStyle(summary).background, "var(--vscode-editor-background)");
      assert.equal(ui.window.getComputedStyle(ui.$(".foot_inner")).background, "var(--vscode-editor-background)");
    }
  });

  it("opens a disclosure and scrolls to an unchecked insertion's text", () => {
    const body = '<details class="disclose" id="note"><summary>Note</summary><span><ins class="change-inserted" id="change-1">ca</ins></span></details>';
    const ui = controls(body, changes.slice(0, 1), []);
    ui.receive({ type: "scrollToId", id: "change-1" });
    assert.equal(ui.$<HTMLDetailsElement>("#note").open, true);
    assert.deepEqual(ui.scrolled, ["change-1"]);
  });

  it("handles keyboard focus, preserves mode commands and keeps menu interaction out of document selections", () => {
    const ui = controls(cart, changes, ["Alice"], "clean");
    const trigger = ui.$("#lyx-change-view");
    trigger.click();
    assert.equal(ui.doc.activeElement, ui.$('button[data-mode="clean"]'));
    ui.$('button[data-mode="tracked"]').click();
    assert.equal(ui.doc.activeElement, ui.$("#lyx-all-authors"));
    assert.equal(parseChangeViewMessage(ui.messages[0]), "tracked");
    ui.tick("Bob");
    ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
    ui.doc.activeElement!.dispatchEvent(new ui.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    assert.equal(ui.doc.activeElement, trigger);
    assert.equal(trigger.getAttribute("aria-expanded"), "false");
    ui.receive({ type: "setMode", mode: "original" });
    assert.equal(ui.doc.body.dataset.mode, "original");
    ui.receive({ type: "setMode", mode: "bad" });
    assert.equal(ui.doc.body.dataset.mode, "original");
    assert.ok(ui.messages.every(msg => msg.type !== "select"));
    assert.equal(parseChangeViewMessage({ type: "changeView", mode: "bad" }), undefined);
  });

  it("omits an empty checklist and treats author names as text", () => {
    const empty = controls("", []);
    assert.equal(empty.$("#lyx-authors"), null);
    assert.equal(empty.$("#lyx-change-view").textContent, "Tracked");
    const name = 'A"></label><script>oops</script>';
    const ui = controls(cart, [{ ...changes[0], author: name }]);
    assert.equal(ui.$<HTMLInputElement>("input[name=author]").value, name);
    assert.equal(ui.doc.querySelectorAll("script").length, 1);
  });

  it("clears the status for a filtered edit and preserves the document selection", async () => {
    const ui = controls();
    const text = ui.$("#change-1").firstChild!;
    const selection = ui.window.getSelection()!;
    selection.setBaseAndExtent(text, 0, text, 2);
    ui.doc.dispatchEvent(new ui.window.Event("selectionchange"));
    assert.ok(ui.messages.some(msg => msg.type === "changeFocus" && msg.id === "change-1"));
    ui.$("#lyx-change-view").click();
    ui.messages.length = 0;
    ui.tick("Alice");
    await Promise.resolve();
    assert.ok(ui.messages.some(msg => msg.type === "changeFocus" && msg.id === null));
    assert.ok(ui.messages.every(msg => msg.type !== "select"));
    assert.equal(selection.toString(), "ca");
  });
});

describe("renderWebviewHtml change views", () => {
  it("bakes the default Tracked mode on body", () => {
    assert.match(render(), /<body data-mode="tracked">/);
  });

  it("bakes an explicit mode", () => {
    assert.match(render("clean"), /<body data-mode="clean">/);
    assert.match(render("original"), /<body data-mode="original">/);
  });

  it("keeps the CSP script nonce and has no remote content", () => {
    const html = render("tracked");
    assert.match(html, /script-src 'nonce-test123'/);
    assert.doesNotMatch(html, /https?:\/\//);
  });

  it("ships the setMode allowlist and changeFocus script", () => {
    const html = render("tracked");
    assert.match(html, /msg\.mode === "original" \|\| msg\.mode === "tracked" \|\| msg\.mode === "clean"/);
    assert.match(html, /post\(\{ type: "changeFocus"/);
    assert.match(html, /closest\("ins\.change-inserted, del\.change-deleted"\)/);
    assert.match(html, /closest\("\[data-ref\]"\)/);
    assert.match(html, /type: "select"/);
    assert.match(html, /window\.addEventListener\("blur"/);
    assert.doesNotMatch(html, /addEventListener\("blur"[\s\S]*type: "select"/);
    assert.match(html, /if \(!owner\) return/);
    assert.match(html, /userSelect === "none"/);
    assert.match(html, /removeAllRanges\(\)/);
    assert.match(html, /clickHitsGlyph/);
    assert.match(html, /suppressSelectUntil/);
    assert.match(html, /selectGestureFromGlyph/);
    assert.match(html, /type: "select", id: null/);
    assert.doesNotMatch(html, /document\.hasFocus\(\)/);
  });

  it("lets the document use the available pane width", () => {
    const { window } = new JSDOM(render());
    const article = window.document.querySelector("article.lyx-live")!;
    assert.match(window.getComputedStyle(article).maxWidth, /^(none)?$/);
  });

  it("centers generated-list and external file buttons on their own rows", () => {
    const body = `<div class="standard" style="text-align: right">
      <button class="outline-list">Table of Contents</button>
      <details class="generated-list" open><summary>Index</summary><ul><li>Term</li></ul></details>
      <div class="float-listings"><details class="external-listing"><summary>Listing: sample.py</summary></details></div>
    </div>`;
    const { window } = new JSDOM(render("tracked", [], body));
    const style = (selector: string) => window.getComputedStyle(window.document.querySelector(selector)!);
    assert.equal(style(".outline-list").display, "block");
    assert.equal(style("div.float-listings").width, "auto");
    for (const selector of [".outline-list", ".generated-list > summary", ".external-listing > summary"]) {
      assert.equal(style(selector).width, "fit-content");
      assert.equal(style(selector).marginInline, "auto");
    }
  });

  it("centers a short caption across the available float width", () => {
    const float = (caption: string) => `<details open class="disclose float float-table"><summary>Float: Table</summary>
      <span class="disclose-body"><figure class="float-table"><div class="float-body">A</div>${caption}</figure></span>
      </details>`;
    const labeled = float('<figcaption><span class="float-caption-prefix">Table 1: </span><span>Reading</span></figcaption>');
    const body = `<div id="wide">${labeled}</div><div id="compact">${float("")}</div><table><tr><td>${labeled}</td></tr></table>`;
    const { window } = new JSDOM(render("tracked", [], body));
    const styleFor = (selector: string) => window.getComputedStyle(window.document.querySelector(selector)!);
    assert.equal(styleFor("#wide details").display, "block");
    assert.equal(styleFor("#wide details").width, "auto");
    assert.equal(styleFor("#wide .disclose-body").width, "auto");
    assert.equal(styleFor("#compact details").width, "max-content");
    assert.equal(styleFor("td details").width, "max-content");
    const caption = window.document.querySelector("figcaption")!;
    const style = window.getComputedStyle(caption);
    assert.equal(style.display, "flex");
    assert.equal(style.width, "fit-content");
    assert.equal(style.marginLeft, "auto");
    assert.equal(style.marginRight, "auto");
    assert.equal(window.getComputedStyle(caption.firstElementChild!).flexShrink, "0");
  });

  it("ships the three-view CSS", () => {
    const html = render("tracked");
    assert.match(html, /body\[data-mode="original"\] ins\.change-inserted/);
    assert.match(html, /body\[data-mode="clean"\] del\.change-deleted/);
    assert.match(html, /body\[data-mode="clean"\] div\.change-deleted/);
    assert.match(html, /ins\.change-author-0, del\.change-author-0/);
    assert.match(html, /ins\.change-author-1, del\.change-author-1/);
  });

  it("ships DL145 chrome non-select CSS (J6)", () => {
    const html = render("tracked");
    assert.match(html, /span\.heading-number/);
    assert.match(html, /nav\.toc/);
    assert.match(html, /div\.bibtexentry/);
    assert.match(html, /user-select:\s*none/);
    // Chip summaries are NOT in the non-select list (object-select / rebuild inset).
    const cssStart = html.indexOf("/* DL145 J6");
    const cssEnd = html.indexOf("span.ref, span.citation", cssStart);
    const block = html.slice(cssStart, cssEnd);
    assert.match(block, /span\.heading-number/);
    assert.match(block, /span\.float-caption-prefix/);
    assert.match(block, /span\.layout-label/);
    assert.match(block, /span\.eqno/);
    assert.match(block, /span\.abstract_label/);
    assert.match(block, /span\.appendix-label/);
    assert.match(block, /div\.nomencl/);
    assert.match(block, /div\.index/);
    assert.equal(block.includes("details.disclose > summary"), false);
  });

  it("posts object select on disclosure summary click (rebuild inset)", () => {
    const html = render("tracked");
    assert.match(html, /closest\("details\.disclose"\)/);
    assert.match(html, /selectedText: ""/);
  });

  it("open inset boxes hug content and cap at the page, not a fixed em width", () => {
    const html = render("tracked");
    const cssStart = html.indexOf("details.disclose[open] {");
    assert.notEqual(cssStart, -1);
    const bodyRule = html.indexOf("details.disclose[open] > .disclose-body {", cssStart);
    assert.notEqual(bodyRule, -1);
    const openBlock = html.slice(cssStart, bodyRule);
    assert.match(openBlock, /width:\s*max-content/);
    assert.match(openBlock, /max-width:\s*100%/);
    assert.equal(openBlock.includes("36em"), false);
    assert.equal(openBlock.includes("28em"), false);
    const bodyEnd = html.indexOf("details.disclose.wrap[open]", bodyRule);
    assert.notEqual(bodyEnd, -1);
    const bodyBlock = html.slice(bodyRule, bodyEnd);
    assert.match(bodyBlock, /width:\s*max-content/);
    assert.match(bodyBlock, /max-width:\s*100%/);
    assert.equal(bodyBlock.includes("36em"), false);
    const boxRule = html.indexOf("div.Boxed, div.Framed");
    assert.notEqual(boxRule, -1);
    const boxBlock = html.slice(boxRule, html.indexOf("div.Frameless", boxRule));
    assert.match(boxBlock, /width:\s*max-content/);
    assert.match(boxBlock, /max-width:\s*100%/);
    assert.match(html, /details\.disclose\.box-full\[open\]/);
    // Kind-specific open rules must not reintroduce a fixed em cap.
    assert.doesNotMatch(html, /details\.disclose[^{]*\[open\][^{]*\{[^}]*min\(\d+em/);
    assert.doesNotMatch(html, /details\.disclose[^{]*\[open\][^{]*\{[^}]*max-width:\s*min\(\d+em/);
  });

  it("paragraph first-line indent does not leak into chip interiors (DL045)", () => {
    const html = render("tracked");
    const start = html.indexOf("details.disclose {");
    assert.notEqual(start, -1);
    const block = html.slice(start, html.indexOf("details.disclose > summary {", start));
    assert.match(block, /text-indent:\s*0/);
  });

  it("Foot / Note / Marginal open bodies shield host paragraph style (DL050)", () => {
    const html = render("tracked");
    assert.match(
      html,
      /details\.disclose\.foot\[open\]\s*>\s*\.foot_inner,[\s\S]*?details\.disclose\.marginal\[open\]\s*>\s*\.disclose-body\s*\{[^}]*text-align:\s*start/,
    );
    assert.match(
      html,
      /details\.disclose\.marginal\[open\]\s*>\s*\.disclose-body\s*\{[^}]*font-weight:\s*normal/,
    );
    assert.match(
      html,
      /details\.disclose\.foot\[open\]\s*>\s*\.foot_inner,[\s\S]*?font-family:\s*var\(--vscode-font-family\)/,
    );
  });

  it("scales LyX's screen font sizes from VS Code's body font", () => {
    const { window } = new JSDOM(renderPacked("tracked"));
    try {
      // jsdom exposes custom properties without resolving var() to pixels.
      const style = window.getComputedStyle(window.document.querySelector("article")!);
      const size = (name: string) => style.getPropertyValue("--lyx-size-" + name).replace(/\s/g, "");
      assert.equal(style.fontSize, "var(--lyx-size-normal)");
      assert.equal(size("normal"), "var(--vscode-font-size,1rem)");
      // LyXRC.h screen sizes in points, with Normal at 10 pt.
      const points = {
        tiny: 5, scriptsize: 7, footnotesize: 8, small: 9,
        large: 12, larger: 14.4, largest: 17.26, huge: 20.74, giant: 24.88,
      };
      for (const [name, pt] of Object.entries(points)) {
        const multiplier = /^calc\(var\(--lyx-size-normal\)\*([\d.]+)\)$/.exec(size(name));
        assert.ok(multiplier, name);
        assert.ok(Math.abs(Number(multiplier[1]) * 10 - pt) < 0.001, name);
      }
    } finally {
      window.close();
    }
  });

  it("uses the saved width and side for open wraps", () => {
    const html = render("tracked");
    const wrapStart = html.indexOf("details.disclose.wrap[open] {");
    assert.notEqual(wrapStart, -1);
    const wrapBlock = html.slice(
      wrapStart,
      html.indexOf("details.disclose.wrap[open] > .disclose-body {", wrapStart),
    );
    assert.match(wrapBlock, /width:\s*var\(--wrap-width/);
    assert.doesNotMatch(wrapBlock, /^\s*width:\s*100%/m);
    assert.match(html, /details\.disclose\.wrap\.wrap-left\[open\]\s*\{[^}]*float:\s*left/);
    assert.match(html, /details\.disclose\.wrap\.wrap-right\[open\]\s*\{[^}]*float:\s*right/);
  });

  it("figure float-body is a block so a note with inline math is not two columns", () => {
    const html = render("tracked");
    assert.match(html, /figure > \.float-body \{ display: block/);
    assert.doesNotMatch(html, /figure > \.float-body \{ display: flex/);
  });

  it("table cells use a dashed off-grid; fills and newlines are chrome", () => {
    const html = render("tracked");
    assert.match(html, /td\.lyx-trim-top/);
    assert.match(
      html,
      /lyx-trim-top\.lyx-trim-l::before[\s\S]*?background: var\(--vscode-editor-background/,
    );
    assert.match(html, /td, th \{ border: none/);
    assert.match(html, /span\.newline \{/);
    assert.match(html, /span\.newline\.linebreak \{/);
    assert.match(html, /span\.hfill \{/);
    assert.match(
      html,
      /span\.hfill \{[\s\S]*?repeating-linear-gradient\(to right, brown/,
    );
    assert.match(html, /div\.standard:has\(\.hfill\)/);
    assert.match(html, /blockquote > div:has\(\.hfill\)/);
    assert.match(html, /li:has\(\.hfill\)/);
    assert.match(html, /flex-wrap:\s*nowrap/);
    assert.match(
      html,
      /div\.lyx-vspace \{[\s\S]*?justify-content:\s*center/,
    );
    assert.match(
      html,
      /span\.hfill\.leftarrowfill,\s*span\.hfill\.rightarrowfill \{[\s\S]*?border-left:\s*none/,
    );
    assert.match(html, /span\.space-mark \{/);
    assert.match(html, /span\.space-mark\.thin \{/);
    assert.match(html, /span\.space-mark\.latex \{[\s\S]*?#8b0000/);
    assert.match(html, /span\.space-mark\.special \{[\s\S]*?royalblue/);
    assert.match(html, /span\.space-mark\.arrow \{/);
    assert.doesNotMatch(html, /lyx-trim-heavy/);
    assert.doesNotMatch(html, /span\.newline::after \{ content: "↵/);
    assert.doesNotMatch(html, /span\.newline\.linebreak::after \{ content: "↵↵/);
  });

  it("inline tables sit on the text baseline (top / middle / bottom)", () => {
    const html = render("tracked");
    assert.match(html, /span\.lyx-tabular \{ display: inline-block/);
    assert.match(html, /span\.lyx-tabular-top \{ vertical-align: baseline/);
    assert.match(html, /span\.lyx-tabular-middle \{ vertical-align: middle/);
    assert.match(html, /span\.lyx-tabular-bottom \{ vertical-align: baseline/);
    assert.match(html, /span\.lyx-tabular-strut \{/);
  });

  it("appendix frame is a top-and-sides border with an unselectable label (DL152)", () => {
    const html = render("tracked");
    assert.match(html, /div\.appendix-frame \{/);
    const start = html.indexOf("div.appendix-frame {");
    const block = html.slice(start, html.indexOf("span.appendix-label", start));
    assert.match(block, /border-top:/);
    assert.match(block, /border-left:/);
    assert.match(block, /border-right:/);
    assert.match(block, /border-bottom:\s*none/);
    assert.match(html, /span\.appendix-label \{/);
  });

  it("marks whole-inset disclosures: inserted underline, deleted label strike + open diagonal", () => {
    const html = render("tracked");
    assert.match(html, /details\[data-change-kind="ins"\] > \*/);
    assert.match(html, /details\[data-change-kind="del"\] > summary/);
    assert.match(html, /details\[data-change-kind="del"\]\[open\] > span::after/);
    assert.match(html, /linear-gradient\(\s*to top left/);
    assert.match(html, /body\[data-mode="tracked"\] details\[data-change-kind\] > summary/);
    assert.match(html, /body\[data-mode="original"\] del\.change-deleted details\.disclose > summary/);
    assert.match(html, /body\[data-mode="original"\] del\.change-deleted details\.disclose\[open\] > span::after/);
    assert.match(html, /body\[data-mode="clean"\] ins\.change-inserted details\.disclose > \*/);
  });
});

describe("renderWebviewHtml recovery warning (DL051)", () => {
  function renderRecovery(opts: {
    stale?: boolean;
    error?: string;
    pending?: boolean;
    diagnostics?: { code: string; message: string }[];
  }): string {
    return renderWebviewHtml({
      title: "LyX Preview: a.lyx",
      stale: opts.stale ?? false,
      pending: opts.pending ?? false,
      error: opts.error,
      mode: "tracked",
      render: {
        contract: "lyx-preview/live-1",
        projection: "live",
        html: "<article class=\"lyx-live\">Hello</article>",
        source: {
          path: "C:/tmp/a.lyx",
          hashAlgorithm: "sha256",
          hashInput: "raw-file-bytes",
          diskHash: "a".repeat(64),
          lineEnding: "lf",
          lineCount: 2,
          fresh: true,
        },
        capabilities: {
          review: false,
          mapping: true,
          outline: true,
          editing: false,
          sourceReveal: false,
        },
        diagnostics: opts.diagnostics ?? [],
        outline: [],
        navigate: {
          figures: [],
          tables: [],
          equations: [],
          labels: [],
          listings: [],
          algorithms: [],
        },
        changes: [],
        tokens: [],
      },
    });
  }

  it("keeps recovery diagnostics visible as text through error, refresh and dirty states", () => {
    fc.assert(fc.property(fc.boolean(), fc.boolean(), fc.boolean(), fc.boolean(),
      fc.constantFrom("PREVIEW_RECOVERED", "TEXTCLASS_FALLBACK"), fc.string({maxLength:50, unit:"grapheme"}),
      (failed, stale, pending, warning, code, suffix) => {
        const value = "Word<&gt; '</li>\" 文 & " + suffix.replaceAll("\0", "�").replace(/\r\n?/g, "\n");
        const diagnostics = [{code:"OTHER",message:value}];
        if (warning) diagnostics.push({code, message: "Recovery " + value});
        const html = renderRecovery({stale, pending, error:failed ? "Failed " + value : undefined, diagnostics});
        const {window} = new JSDOM(html);
        try {
          const doc = window.document;
          const banner = doc.querySelector("#lyx-banner");
          const kind = failed ? "error" : pending ? "pending" : stale ? "stale" : warning ? "warning" : undefined;
          assert.equal(banner?.className, kind && "banner " + kind);
          if (kind === "error") assert.equal(banner?.textContent, "Failed " + value);
          if (kind === "warning") assert.equal(banner?.textContent, "Recovery " + value);
          assert.deepEqual([...doc.querySelectorAll(".diagnostics li")].map(el => el.textContent),
            diagnostics.map(d => d.code + " " + d.message));
          assert.equal(doc.querySelector("article")?.textContent, "Hello");
          assert.equal(doc.querySelectorAll("script").length, 0);
          const csp = doc.querySelector("meta[http-equiv]")!.getAttribute("content")!;
          assert.match(csp, /default-src 'none'/);
          assert.match(csp, /script-src 'none'/);
        } finally { window.close(); }
      }), {numRuns: 32});
  });

  it("shows a warning banner and the article when the file was recovered", () => {
    const html = renderRecovery({
      diagnostics: [{
        code: "PREVIEW_RECOVERED",
        message: "This file is incomplete. Preview shows what it can. Close every paragraph and end the document in LyX, or with lq, so the file saves cleanly.",
      }],
    });
    assert.match(html, /class="banner warning"/);
    assert.match(html, /This file is incomplete/);
    assert.match(html, /<article class="lyx-live">Hello<\/article>/);
    assert.match(html, /class="diagnostics"/);
  });

  it("keeps the stale banner when the editor is dirty (JC2)", () => {
    const html = renderRecovery({
      stale: true,
      diagnostics: [{
        code: "PREVIEW_RECOVERED",
        message: "This file is incomplete. Preview shows what it can.",
      }],
    });
    assert.match(html, /class="banner stale"/);
    assert.match(html, /Unsaved edits — save to refresh the preview/);
    assert.doesNotMatch(html, /class="banner warning"/);
    assert.match(html, /This file is incomplete/);
  });

  it("keeps the error banner unchanged", () => {
    const html = renderRecovery({
      error: "Could not read file: a.lyx",
      diagnostics: [{
        code: "PREVIEW_RECOVERED",
        message: "This file is incomplete. Preview shows what it can.",
      }],
    });
    assert.match(html, /class="banner error"/);
    assert.match(html, /Could not read file/);
    assert.doesNotMatch(html, /class="banner warning"/);
  });
});

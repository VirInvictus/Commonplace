"use strict";

const wrapper = document.getElementById("wrapper");
const scrollByNote = new Map();
let note = "";
let sourceLines = [];
let revision = 0;

function notifyHost(channel, value) {
  window.webkit?.messageHandlers?.[channel]?.postMessage(value);
}

function linkWikiText(root) {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const candidates = [];
  while (walker.nextNode()) {
    const node = walker.currentNode;
    if (!node.parentElement.closest("a, code, pre, .math, .mermaid, .ambiguous")
        && node.data.includes("[[")) {
      candidates.push(node);
    }
  }
  for (const node of candidates) {
    const pattern = /\[\[([^\[\]\r\n]+)\]\]/gu;
    const fragment = document.createDocumentFragment();
    let end = 0;
    for (const match of node.data.matchAll(pattern)) {
      if (match[1].trim() !== match[1]) continue;
      fragment.append(node.data.slice(end, match.index));
      if (window.webkit?.messageHandlers?.cpWiki) {
        const link = document.createElement("a");
        link.href = "#";
        link.dataset.wiki = match[1];
        link.textContent = match[1];
        fragment.append(link);
      } else {
        fragment.append(match[0]);
      }
      end = match.index + match[0].length;
    }
    fragment.append(node.data.slice(end));
    node.replaceWith(fragment);
  }
}

function enhance(root) {
  for (const element of root.querySelectorAll("[data-math-style]")) {
    if (!window.katex) break;
    try {
      window.katex.render(element.textContent, element, {
        displayMode: element.dataset.mathStyle === "display",
        trust: false,
        throwOnError: false,
      });
    } catch (error) {
      console.warn("Commonplace could not render math", error);
    }
  }

  const diagrams = [];
  for (const code of root.querySelectorAll("pre > code.language-mermaid")) {
    if (!window.mermaid) break;
    const diagram = document.createElement("div");
    diagram.className = "mermaid";
    diagram.textContent = code.textContent;
    const pre = code.parentElement;
    if (pre.dataset.sourcepos) diagram.dataset.sourcepos = pre.dataset.sourcepos;
    pre.replaceWith(diagram);
    diagrams.push(diagram);
  }
  for (const code of root.querySelectorAll("pre > code[class^='language-']:not(.language-mermaid)")) {
    if (!code.dataset.mathStyle && window.hljs) window.hljs.highlightElement(code);
  }
  if (diagrams.length) {
    window.mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme: window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "default",
    });
    return window.mermaid.run({nodes: diagrams, suppressErrors: true}).catch(
      error => console.warn("Commonplace could not render a diagram", error),
    );
  }
  return Promise.resolve();
}

function originalLine(node) {
  const markdownLine = Number.parseInt(node.dataset.sourcepos ?? "", 10);
  return sourceLines[markdownLine - 1] ?? 0;
}

function scrollAnchor() {
  const rootY = window.scrollY;
  for (const candidate of wrapper.querySelectorAll("[data-sourcepos]")) {
    const rect = candidate.getBoundingClientRect();
    if (rect.bottom > 1) {
      return {line: originalLine(candidate), offset: rect.top, y: rootY};
    }
  }
  return {line: 0, offset: 0, y: rootY};
}

function restoreScroll(saved) {
  if (!saved) {
    window.scrollTo(0, 0);
    return;
  }
  const anchor = [...wrapper.querySelectorAll("[data-sourcepos]")]
    .find(element => originalLine(element) === saved.line);
  const y = anchor
    ? anchor.getBoundingClientRect().top + window.scrollY - saved.offset
    : saved.y;
  window.scrollTo(0, y);
}

window.cpUpdate = async (markup, mapping, identity, css) => {
  const generation = ++revision;
  if (note) scrollByNote.set(note, scrollAnchor());
  note = identity;
  sourceLines = mapping.split(",").map(Number);
  document.getElementById("cp-theme").textContent = css;
  wrapper.innerHTML = markup;
  linkWikiText(wrapper);
  await enhance(wrapper);
  if (generation === revision) restoreScroll(scrollByNote.get(note));
};

document.addEventListener("click", event => {
  const link = event.target.closest("a[data-wiki]");
  if (link) {
    event.preventDefault();
    notifyHost("cpWiki", link.dataset.wiki);
  }
});
document.addEventListener("dblclick", event => {
  const block = event.target.closest("[data-sourcepos]");
  if (block && !event.target.closest("a")) {
    const line = originalLine(block);
    if (line) notifyHost("cpLine", String(line));
  }
});

if (wrapper.dataset.staticExport === "true") {
  enhance(wrapper);
}

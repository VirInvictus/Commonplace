# Offline preview assets

The browser distributions come from the versioned npm releases below.
Commonplace serves them from its own preview resource scheme and
ships their upstream license files alongside them.

| Package | Version | Distribution files |
| --- | --- | --- |
| [KaTeX](https://www.npmjs.com/package/katex/v/0.19.4) | 0.19.4 | Minified browser script, stylesheet, and WOFF2 fonts |
| [Mermaid](https://www.npmjs.com/package/mermaid/v/11.17.2) | 11.17.2 | Minified standalone browser bundle |
| [highlight.js](https://www.npmjs.com/package/@highlightjs/cdn-assets/v/11.13.0) | 11.13.0 | Minified browser script and light/dark GitHub styles |
| [Source Serif 4](https://github.com/adobe-fonts/source-serif) | 4 (variable) | Roman and italic, recompressed from `../fonts` as WOFF2; license in `../fonts/SourceSerif4-LICENSE.md` |

The application code lives in `preview.js` and `preview.css`.

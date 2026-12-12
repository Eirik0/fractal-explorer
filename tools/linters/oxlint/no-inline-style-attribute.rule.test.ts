import { noInlineStyleAttributeRule } from "./no-inline-style-attribute.rule.ts";
import { testOxlintRule } from "./test.utils.ts";

testOxlintRule("project/no-inline-style-attribute", noInlineStyleAttributeRule, {
  valid: [
    {
      name: "allows CSSOM style property assignments and non-style setAttribute calls",
      code: `
        element.style.backgroundColor = color;
        document.documentElement.style.setProperty("--color-fg", value);
        element.setAttribute("aria-label", "Palette swatch");
        element.setAttributeNS(undefined, "data-state", "active");
      `,
    },
  ],
  invalid: [
    {
      name: "rejects setAttribute('style', ...) with string or template literal in any case",
      code: `
        element.setAttribute("style", "color: red");
        element.setAttribute("STYLE", "color: blue");
        element.setAttribute(\`style\`, "display: none");
      `,
      errors: [
        {
          message:
            /Setting the inline 'style' attribute via setAttribute\/setAttributeNS is blocked by strict CSP/u,
        },
        {
          message:
            /Setting the inline 'style' attribute via setAttribute\/setAttributeNS is blocked by strict CSP/u,
        },
        {
          message:
            /Setting the inline 'style' attribute via setAttribute\/setAttributeNS is blocked by strict CSP/u,
        },
      ],
    },
    {
      name: "rejects optional-chained, computed-member, and setAttributeNS inline style calls",
      code: `
        element?.setAttribute("style", "opacity: 0.5");
        element["setAttribute"]("style", "opacity: 0.5");
        element.setAttributeNS(undefined, "style", "color: green");
      `,
      errors: [
        {
          message:
            /Setting the inline 'style' attribute via setAttribute\/setAttributeNS is blocked by strict CSP/u,
        },
        {
          message:
            /Setting the inline 'style' attribute via setAttribute\/setAttributeNS is blocked by strict CSP/u,
        },
        {
          message:
            /Setting the inline 'style' attribute via setAttribute\/setAttributeNS is blocked by strict CSP/u,
        },
      ],
    },
    {
      name: "rejects direct and computed style.cssText assignments",
      code: `
        element.style.cssText = "color: red";
        element.style["cssText"] = "opacity: 0.5";
      `,
      errors: [
        { message: /Assigning raw inline CSS via 'style\.cssText' is forbidden/u },
        { message: /Assigning raw inline CSS via 'style\.cssText' is forbidden/u },
      ],
    },
  ],
});

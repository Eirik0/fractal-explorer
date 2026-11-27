import { definePlugin, Rule } from "html-validate";

const CANONICAL_ATTRIBUTES = ["class", "id", "name", "src", "for", "type", "rel", "href", "value", "title", "alt", "role"];

const CANONICAL_ORDER_MAP = new Map(CANONICAL_ATTRIBUTES.map((attribute, index) => [attribute, index]));

function compareAttributes(left, right) {
  const leftRank = CANONICAL_ORDER_MAP.get(left);
  const rightRank = CANONICAL_ORDER_MAP.get(right);

  if (leftRank !== undefined && rightRank !== undefined) {
    return leftRank - rightRank;
  }
  if (leftRank !== undefined) return -1;
  if (rightRank !== undefined) return 1;
  return left.localeCompare(right);
}

class AttrSortedRule extends Rule {
  documentation() {
    return {
      description: "Attributes must follow canonical priority order followed alphabetically by remaining attributes.",
    };
  }

  setup() {
    this.on("element:ready", event => {
      const attributes = event.target.attributes;
      if (attributes.length < 2) return;

      const keys = attributes.map(attribute => attribute.key);
      const expectedKeys = [...keys].toSorted(compareAttributes);

      for (const [index, attribute] of attributes.entries()) {
        if (attribute.key !== expectedKeys[index]) {
          this.report({
            node: event.target,
            location: attribute.keyLocation,
            message: `Attributes on <${event.target.tagName}> are out of order; expected '${expectedKeys.join(", ")}' (got '${keys.join(", ")}').`,
          });
          return;
        }
      }
    });
  }
}

class NoInlineScriptRule extends Rule {
  documentation() {
    return {
      description: "Inline <script> elements are forbidden; load external module scripts via src instead.",
    };
  }

  setup() {
    this.on("element:ready", event => {
      const element = event.target;
      if (element.tagName !== "script") return;

      if (!element.hasAttribute("src") || element.textContent.trim().length > 0) {
        this.report({
          node: element,
          message: "Inline <script> content is forbidden; reference an external script via 'src'.",
        });
      }
    });
  }
}

class RequireMainRule extends Rule {
  documentation() {
    return {
      description: "HTML documents must include a <main> landmark element.",
    };
  }

  setup() {
    this.on("dom:ready", event => {
      const mainElements = event.document.querySelectorAll("main");
      if (mainElements.length === 0) {
        this.report({
          node: event.document.root,
          message: "Document must contain a <main> element.",
        });
      }
    });
  }
}

export default definePlugin({
  name: "strict-html",
  rules: {
    "strict-html/attr-sorted": AttrSortedRule,
    "strict-html/no-inline-script": NoInlineScriptRule,
    "strict-html/require-main": RequireMainRule,
  },
});

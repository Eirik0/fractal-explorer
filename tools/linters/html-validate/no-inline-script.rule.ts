import { Rule, type RuleDocumentation } from "html-validate";

export class NoInlineScriptRule extends Rule {
  public override documentation(): RuleDocumentation {
    return {
      description: "Inline <script>, <style>, and on* event handler attributes are forbidden.",
    };
  }

  public override setup(): void {
    this.on("element:ready", event => {
      const element = event.target;

      for (const attribute of element.attributes) {
        if (attribute.key.toLowerCase().startsWith("on")) {
          this.report({
            node: element,
            location: attribute.keyLocation,
            message: `Inline event handler attribute '${attribute.key}' is forbidden; attach listeners in TypeScript.`,
          });
        }
      }

      if (element.tagName === "style") {
        this.report({
          node: element,
          message: "Inline <style> elements are forbidden; move styles to an external stylesheet.",
        });
        return;
      }

      if (element.tagName !== "script") return;

      const srcValue = element.getAttribute("src")?.value;
      const hasNonEmptySrc = typeof srcValue === "string" && srcValue.trim().length > 0;
      if (!hasNonEmptySrc || element.textContent.trim().length > 0) {
        this.report({
          node: element,
          message: "Inline <script> content is forbidden; reference an external script via 'src'.",
        });
      }
    });
  }
}

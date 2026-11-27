import { Rule, type RuleDocumentation } from "html-validate";

export class NoInlineScriptRule extends Rule {
  public override documentation(): RuleDocumentation {
    return {
      description: "Inline <script> elements are forbidden; load external module scripts via src instead.",
    };
  }

  public override setup(): void {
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

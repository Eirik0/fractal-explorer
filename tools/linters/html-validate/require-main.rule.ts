import { Rule, type RuleDocumentation } from "html-validate";

export class RequireMainRule extends Rule {
  public override documentation(): RuleDocumentation {
    return {
      description: "HTML documents must include a <main> landmark element.",
    };
  }

  public override setup(): void {
    this.on("dom:ready", event => {
      const visibleMainElements = event.document
        .querySelectorAll("main")
        .filter(element => !element.hasAttribute("hidden"));
      if (visibleMainElements.length === 0) {
        this.report({
          node: event.document.root,
          message: "Document must contain a visible <main> element.",
        });
      }
    });
  }
}

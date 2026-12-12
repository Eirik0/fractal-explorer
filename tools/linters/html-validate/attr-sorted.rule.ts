import { Rule, type RuleDocumentation } from "html-validate";

const CANONICAL_ATTRIBUTES = [
  "class",
  "id",
  "name",
  "src",
  "for",
  "type",
  "rel",
  "href",
  "value",
  "title",
  "alt",
  "role",
] as const;

const CANONICAL_ORDER_MAP = new Map<string, number>(
  CANONICAL_ATTRIBUTES.map((attribute, index) => [attribute, index]),
);

function compareAttributes(left: string, right: string): number {
  const leftRank = CANONICAL_ORDER_MAP.get(left);
  const rightRank = CANONICAL_ORDER_MAP.get(right);

  if (leftRank !== undefined && rightRank !== undefined) {
    return leftRank - rightRank;
  }
  if (leftRank !== undefined) return -1;
  if (rightRank !== undefined) return 1;
  return left < right ? -1 : left > right ? 1 : 0;
}

export class AttrSortedRule extends Rule {
  public override documentation(): RuleDocumentation {
    return {
      description:
        "Attributes must follow canonical priority order followed alphabetically by remaining attributes.",
    };
  }

  public override setup(): void {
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

import { safeUrlSinkRule } from "./safe_url_sink.ts";
import { testOxlintRule } from "./test_support.ts";

testOxlintRule("project/safe-url-sink", safeUrlSinkRule, {
  valid: [
    {
      name: "allows allowlisted static http/https/blob/relative literals, URL.createObjectURL, and validator helpers while ignoring non-location assign/replace",
      code: `
        anchor.href = "https://example.com/docs";
        anchor.href = "./export.png";
        anchor.href = "/launch";
        anchor.href = "#preset";
        anchor.href = URL.createObjectURL(blob);
        anchor.href = globalThis.URL.createObjectURL(blob);
        anchor.href = validateSafeUrl(rawInput);
        image.src = toSafeUrl(rawInput);
        anchor.setAttribute("href", "https://example.com");
        window.open("https://example.com", "_blank", "noopener");
        location.assign("/home");
        globalThis.location.replace(validateSafeUrl(nextUrl));
        const copy = Object.assign({}, source);
        const text = rawInput.replace("a", "b");
        const currentHref = anchor.href;
        void copy;
        void text;
        void currentHref;
      `,
    },
  ],
  invalid: [
    {
      name: "rejects javascript:/data:/protocol-relative literals, untrusted dynamic URLs, and srcdoc assignments across DOM and navigation sinks",
      code: `
        anchor.href = "javascript:alert(1)";
        image.src = "data:text/html,boom";
        anchor.href = "//evil.example/payload";
        anchor.href = "/\\\\evil.example/payload";
        anchor.href = untrustedUrl;
        anchor.setAttribute("href", untrustedUrl);
        anchor.setAttributeNS(undefined, "SRC", "javascript:void(0)");
        frame.srcdoc = "<p>raw</p>";
        frame.setAttribute("srcdoc", "<p>raw</p>");
        window.open(untrustedUrl);
        open("javascript:alert(1)");
        location = untrustedUrl;
        window.location = "data:text/html,hi";
        location.assign(untrustedUrl);
        globalThis.location.replace(untrustedUrl);
      `,
      errors: [
        { message: /URL passed to '\.href' must be an allowlisted/u },
        { message: /URL passed to '\.src' must be an allowlisted/u },
        { message: /URL passed to '\.href' must be an allowlisted/u },
        { message: /URL passed to '\.href' must be an allowlisted/u },
        { message: /URL passed to '\.href' must be an allowlisted/u },
        { message: /URL passed to 'setAttribute\('href'\)' must be an allowlisted/u },
        { message: /URL passed to 'setAttributeNS\('src'\)' must be an allowlisted/u },
        { message: /Assigning to 'srcdoc' is forbidden/u },
        { message: /Setting 'srcdoc' via setAttribute\(\) is forbidden/u },
        { message: /URL passed to 'open\(\)' must be an allowlisted/u },
        { message: /URL passed to 'open\(\)' must be an allowlisted/u },
        { message: /URL passed to 'location' must be an allowlisted/u },
        { message: /URL passed to 'location' must be an allowlisted/u },
        { message: /URL passed to 'location\.assign\(\)' must be an allowlisted/u },
        { message: /URL passed to 'location\.replace\(\)' must be an allowlisted/u },
      ],
    },
  ],
});

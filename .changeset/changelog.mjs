// Writes only what the changeset says: the app shows the same text to its users.
// Comments are for the release pull request, see release.mjs.
export default {
  getReleaseLine: async ({ summary }) => {
    // A long one brings its own headings, see release.mjs.
    const text = summary.replace(/ *<!--[\s\S]*?-->/g, "").trim();
    if (/^### /m.test(text)) return text.startsWith("### ") ? `${text}\n` : `### 概述\n\n${text}\n`;
    const [first, ...rest] = text.split(/\r?\n/);
    // Its own heading, or it would fall under the last one of the changeset before it.
    return `### 修复和改进\n\n${[`- ${first.replace(/^-\s+/, "")}`, ...rest].join("\n")}\n`;
  },
  getDependencyReleaseLine: async () => "",
};

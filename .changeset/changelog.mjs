// Writes only what the changeset says: the app shows the same text to its users.
export default {
  getReleaseLine: async ({ summary }) => {
    // A long one brings its own headings, see release.mjs.
    if (/^### /m.test(summary)) return `${summary.trim()}\n`;
    const [first, ...rest] = summary.trim().split(/\r?\n/);
    return [`- ${first.replace(/^-\s+/, "")}`, ...rest].join("\n");
  },
  getDependencyReleaseLine: async () => "",
};

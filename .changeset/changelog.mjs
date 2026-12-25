// Writes only what the changeset says: the app shows the same text to its users.
export default {
  getReleaseLine: async ({ summary }) => {
    const [first, ...rest] = summary.trim().split(/\r?\n/);
    return [`- ${first.replace(/^-\s+/, "")}`, ...rest].join("\n");
  },
  getDependencyReleaseLine: async () => "",
};

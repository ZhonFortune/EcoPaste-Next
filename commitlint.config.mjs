import conventional from "@commitlint/config-conventional";

const [, , allowedTypes] = conventional.rules["type-enum"];

export default {
  extends: ["@commitlint/config-conventional"],
  plugins: [
    {
      rules: {
        "type-enum-case-insensitive": ({ type }) => {
          return [
            !type || allowedTypes.includes(type.toLowerCase()),
            `type must be one of [${allowedTypes.join(", ")}] (case insensitive)`,
          ];
        },
      },
    },
  ],
  rules: {
    "body-max-line-length": [0],
    "subject-case": [0],
    "type-case": [0],
    "type-enum": [0],
    "type-enum-case-insensitive": [2, "always"],
  },
};

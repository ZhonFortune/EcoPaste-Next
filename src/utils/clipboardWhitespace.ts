/** 判断剪贴板文本是否完全由 Unicode 空白字符组成。 */
export function isClipboardWhitespace(text: string): boolean {
  return /^\p{White_Space}+$/u.test(text);
}

/** 用等长的可见符号展示纯空白文本，供列表和预览使用。 */
export function showClipboardWhitespace(text: string): string {
  return text.replace(/\p{White_Space}/gu, (character) => {
    switch (character) {
      case "\t":
        return "␉";
      case "\n":
        return "␊";
      case "\r":
        return "␍";
      case " ":
        return "␠";
      default:
        return "␣";
    }
  });
}

const exactJsonTokens = /"(?:\\[\s\S]|[^"\\])*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null|[{}\[\]:,]/g;
const jsonKeySuffix = /[\t\n\r ]*:/y;

class JsonNumber {
  constructor(source) {
    this.source = source;
  }
}

function parseExactJson(source) {
  JSON.parse(source);
  const values = [];
  const tagged = source.replace(exactJsonTokens, (token, offset) => {
    const start = token[0];
    if (start === '"') {
      jsonKeySuffix.lastIndex = offset + token.length;
      if (jsonKeySuffix.test(source)) return token;
      values.push(JSON.parse(token));
    } else if (start === '-' || (start >= '0' && start <= '9')) {
      values.push(new JsonNumber(token));
    } else {
      return token;
    }
    return '"' + (values.length - 1) + '"';
  });
  return JSON.parse(tagged, (_, value) => typeof value === 'string' ? values[Number(value)] : value);
}

function formatExactJson(source) {
  JSON.parse(source);
  const tokens = source.match(exactJsonTokens);
  let depth = 0;
  const output = [];
  const newLine = () => '\n' + '  '.repeat(depth);
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    if (token === '{' || token === '[') {
      const close = token === '{' ? '}' : ']';
      if (tokens[i + 1] === close) {
        output.push(token + close);
        i++;
      } else {
        depth++;
        output.push(token, newLine());
      }
    } else if (token === '}' || token === ']') {
      depth--;
      output.push(newLine(), token);
    } else if (token === ',') {
      output.push(token, newLine());
    } else {
      output.push(token === ':' ? ': ' : token);
    }
  }
  return output.join('');
}

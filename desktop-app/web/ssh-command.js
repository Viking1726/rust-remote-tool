export function parseSshShortcut(command) {
  const tokens = splitShellWords(command.trim());
  if (tokens[0] !== "ssh") {
    return null;
  }

  let port = 22;
  let destination = null;
  let key = null;
  let user = null;
  let jump = null;

  for (let index = 1; index < tokens.length; index += 1) {
    const token = tokens[index];

    if (token === "-p" && tokens[index + 1]) {
      port = Number(tokens[index + 1]) || 22;
      index += 1;
      continue;
    }

    if (token === "-i" && tokens[index + 1]) {
      key = tokens[index + 1];
      index += 1;
      continue;
    }

    if (token === "-l" && tokens[index + 1]) {
      user = tokens[index + 1];
      index += 1;
      continue;
    }

    if (token === "-J" && tokens[index + 1]) {
      jump = parseJumpSpec(tokens[index + 1]);
      index += 1;
      continue;
    }

    if (token === "-o" && tokens[index + 1]) {
      const option = tokens[index + 1];
      if (option.startsWith("ProxyJump=")) {
        jump = parseJumpSpec(option.slice("ProxyJump=".length));
      }
      index += 1;
      continue;
    }

    if (!token.startsWith("-") && !destination) {
      destination = token;
    }
  }

  if (!destination) {
    return null;
  }

  const match = destination.match(/^(?:(?<user>[^@]+)@)?(?<host>.+)$/);
  if (!match?.groups?.host) {
    return null;
  }

  return {
    host: match.groups.host,
    user: match.groups.user || user || "root",
    port,
    key,
    jump,
  };
}

export function parseJumpSpec(value) {
  const spec = value.trim();
  if (!spec) {
    return null;
  }

  const pieces = spec.split(",");
  if (pieces.length > 1) {
    return null;
  }

  const match = pieces[0].match(/^(?:(?<user>[^@]+)@)?(?<host>[^:]+)(?::(?<port>\d+))?$/);
  if (!match?.groups?.host) {
    return null;
  }

  return {
    host: match.groups.host,
    user: match.groups.user || "root",
    port: Number(match.groups.port) || 22,
    key: null,
  };
}

export function parseJumpInput(value) {
  const input = value.trim();
  if (!input) {
    return null;
  }

  if (input.startsWith("ssh ")) {
    return parseSshShortcut(input);
  }

  return parseJumpSpec(input);
}

function splitShellWords(command) {
  const words = [];
  let current = "";
  let quote = null;

  for (let index = 0; index < command.length; index += 1) {
    const char = command[index];

    if (char === "\\" && index + 1 < command.length) {
      current += command[index + 1];
      index += 1;
      continue;
    }

    if (quote) {
      if (char === quote) {
        quote = null;
      } else {
        current += char;
      }
      continue;
    }

    if (char === "'" || char === '"') {
      quote = char;
      continue;
    }

    if (/\s/.test(char)) {
      if (current) {
        words.push(current);
        current = "";
      }
      continue;
    }

    current += char;
  }

  if (current) {
    words.push(current);
  }

  return words;
}

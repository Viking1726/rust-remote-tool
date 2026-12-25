export function createSecretEntry(source = {}) {
  return {
    password: typeof source.password === "string" ? source.password : "",
    passphrase: typeof source.passphrase === "string" ? source.passphrase : "",
    sudoPassword: typeof source.sudoPassword === "string" ? source.sudoPassword : "",
    jumpPassword: typeof source.jumpPassword === "string" ? source.jumpPassword : "",
    jumpPassphrase: typeof source.jumpPassphrase === "string" ? source.jumpPassphrase : "",
  };
}

export function hasAnySecret(entry = {}) {
  return Boolean(
    entry.password ||
      entry.passphrase ||
      entry.sudoPassword ||
      entry.jumpPassword ||
      entry.jumpPassphrase,
  );
}

export function hostUsesKeychainSecrets(host = {}) {
  return Boolean(
    host.hasPassword ||
      host.hasPassphrase ||
      host.hasSudoPassword ||
      host.hasJumpPassword ||
      host.hasJumpPassphrase,
  );
}

export function stripHostSecrets(host, secretEntry = createSecretEntry(host)) {
  const secret = createSecretEntry(secretEntry);
  return {
    id: host.id,
    name: host.name,
    command: host.command,
    jumpCommand: host.jumpCommand || "",
    hasPassword: Boolean(secret.password || host.hasPassword),
    hasPassphrase: Boolean(secret.passphrase || host.hasPassphrase),
    hasSudoPassword: Boolean(secret.sudoPassword || host.hasSudoPassword),
    hasJumpPassword: Boolean(secret.jumpPassword || host.hasJumpPassword),
    hasJumpPassphrase: Boolean(secret.jumpPassphrase || host.hasJumpPassphrase),
  };
}

export function extractPlaintextSecrets(hosts = []) {
  const secretsToMigrate = {};
  let hasPlaintext = false;

  const sanitizedHosts = hosts.map((host) => {
    const entry = createSecretEntry(host);
    if (hasAnySecret(entry)) {
      hasPlaintext = true;
      secretsToMigrate[host.id] = entry;
      return stripHostSecrets(host, entry);
    }

    if (
      "password" in host ||
      "passphrase" in host ||
      "sudoPassword" in host ||
      "jumpPassword" in host ||
      "jumpPassphrase" in host
    ) {
      return stripHostSecrets(host, entry);
    }

    return host;
  });

  return {
    hasPlaintext,
    secretsToMigrate,
    sanitizedHosts,
  };
}

export function mergeHostWithSecrets(host, secretEntry = {}) {
  const secret = createSecretEntry(secretEntry);
  return {
    ...host,
    password: secret.password || host.password || "",
    passphrase: secret.passphrase || host.passphrase || "",
    sudoPassword: secret.sudoPassword || host.sudoPassword || "",
    jumpPassword: secret.jumpPassword || host.jumpPassword || "",
    jumpPassphrase: secret.jumpPassphrase || host.jumpPassphrase || "",
  };
}

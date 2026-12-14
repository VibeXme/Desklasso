# Sourced by release.yml. Writes the signing key to $keystore and names the secret that is wrong.
# Never prints a secret value.
bad() { echo "::error title=Android signing key::$1"; exit 1; }
for name in VMAX_ANDROID_KEYSTORE_BASE64 VMAX_ANDROID_KEYSTORE_PASSWORD VMAX_ANDROID_KEY_ALIAS VMAX_ANDROID_KEY_PASSWORD; do
  # Pasting into the GitHub form often adds spaces or line breaks around the value.
  value=$(printf '%s' "${!name}" | tr -d '\r\n' | sed 's/^[[:space:]]*//; s/[[:space:]]*$//')
  [[ -n "$value" ]] || bad "The secret $name is missing or empty."
  export "$name=$value"
done
printf '%s' "$VMAX_ANDROID_KEYSTORE_BASE64" | tr -d '[:space:]' | base64 --decode >"$keystore" 2>/dev/null ||
  bad "VMAX_ANDROID_KEYSTORE_BASE64 is not valid base64. Paste the whole content of VMAX_ANDROID_KEYSTORE_BASE64.txt and nothing else."
keytool -list -keystore "$keystore" -storepass:env VMAX_ANDROID_KEYSTORE_PASSWORD >/dev/null 2>&1 ||
  bad "The key does not open: VMAX_ANDROID_KEYSTORE_PASSWORD is wrong, or VMAX_ANDROID_KEYSTORE_BASE64 is incomplete."
keytool -list -keystore "$keystore" -storepass:env VMAX_ANDROID_KEYSTORE_PASSWORD -alias "$VMAX_ANDROID_KEY_ALIAS" >/dev/null 2>&1 ||
  bad "VMAX_ANDROID_KEY_ALIAS does not name a key in the keystore."
keytool -certreq -keystore "$keystore" -storepass:env VMAX_ANDROID_KEYSTORE_PASSWORD -alias "$VMAX_ANDROID_KEY_ALIAS" -keypass:env VMAX_ANDROID_KEY_PASSWORD >/dev/null 2>&1 ||
  bad "VMAX_ANDROID_KEY_PASSWORD is wrong."

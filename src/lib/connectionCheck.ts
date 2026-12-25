/** What the `nat_type` command found, in words that say what to do about it. */
export function explainNat(found: string): string {
  if (found.startsWith("open or cone")) return "Good. Others can usually connect to this device directly.";
  if (found.startsWith("address-dependent")) return "Good. Most people can connect to this device directly.";
  if (found.startsWith("symmetric, several")) return "Difficult. Direct connections rarely work here, so streams go through a relay with more delay. Another network can be faster.";
  if (found.startsWith("symmetric")) return "Mixed. Some people connect directly, others go through a relay with more delay.";
  if (found.startsWith("UDP blocked")) return "Blocked. This network stops the traffic Desklasso uses, or this device is offline. Try another network.";
  return "No clear answer this time. Try again in a moment.";
}

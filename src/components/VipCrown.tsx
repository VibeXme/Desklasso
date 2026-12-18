import { Crown } from "lucide-react";
import type { UserBadge } from "../lib/friends";

interface VipCrownProps {
  badge?: UserBadge | null;
  compact?: boolean;
}

export function VipCrown({ badge, compact = false }: VipCrownProps) {
  if (!badge?.vip) return null;
  const label = badge.label?.trim() || "VIP";
  return (
    <span className="vmax-vip-crown" title={label}>
      <Crown size={compact ? 11 : 12} strokeWidth={2.3} aria-hidden="true" />
      {!compact && <span>{label}</span>}
    </span>
  );
}

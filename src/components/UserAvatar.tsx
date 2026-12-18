import type { CSSProperties } from "react";
import { safeAvatarUrl } from "../lib/avatar";

interface UserAvatarProps {
  name: string;
  avatar?: string | null;
  size?: "sm" | "md" | "lg";
  className?: string;
}

const SIZE_STYLE: Record<"sm" | "md" | "lg", CSSProperties | undefined> = {
  sm: undefined,
  md: undefined,
  lg: { width: 44, height: 44, fontSize: 18 },
};

export function UserAvatar({ name, avatar, size = "md", className }: UserAvatarProps) {
  const safeSrc = safeAvatarUrl(avatar);
  const initial = (name.trim() || "V").charAt(0).toUpperCase();
  const classes = ["vmax-avatar", size === "sm" ? "vmax-avatar-small" : "", className ?? ""].filter(Boolean).join(" ");
  return (
    <span className={classes} style={SIZE_STYLE[size]} aria-hidden="true">
      {safeSrc ? <img src={safeSrc} alt="" /> : initial}
    </span>
  );
}

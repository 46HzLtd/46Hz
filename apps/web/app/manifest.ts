import type { MetadataRoute } from "next";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";

export const dynamic = "force-static";

export default function manifest(): MetadataRoute.Manifest {
  const brand = BUILD_DEFAULTS.brand;
  return {
    name: brand.title,
    short_name: brand.name,
    description: brand.tagline,
    start_url: "/",
    display: "standalone",
    background_color: "#faf8f5",
    theme_color: "#2f5d50",
    icons: [
      {
        src: "/icon.svg",
        sizes: "any",
        type: "image/svg+xml"
      }
    ]
  };
}

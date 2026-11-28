import { PrivacyView } from "@/components/views/PrivacyView";

// The public privacy policy: static text from shared/locales, live facts from GET /config/public in the browser.
export default function Page() {
  return <PrivacyView />;
}

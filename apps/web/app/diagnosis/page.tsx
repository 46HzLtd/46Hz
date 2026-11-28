import { DiagnosisView } from "@/components/views/DiagnosisView";

// Public connection diagnosis: static text prerendered; live request echo and browser checks run in the browser.
export default function Page() {
  return <DiagnosisView />;
}

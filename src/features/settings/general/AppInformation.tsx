import packageJson from "../../../../package.json";

export function AppInformation() {
  return (
    <section className="rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">App information</h2>
      <div className="mt-4 flex items-center justify-between">
        <span className="text-sm font-medium">Version</span>
        <span className="text-sm text-muted-foreground">
          {packageJson.version}
        </span>
      </div>
    </section>
  );
}

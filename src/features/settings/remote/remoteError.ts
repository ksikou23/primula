export function remoteErrorKey(
  error: string,
): "remoteAdmin.missingRuntime" | "remoteAdmin.invalidGstreamerPath" | null {
  switch (error) {
    case "remote_dependency_missing":
      return "remoteAdmin.missingRuntime";
    case "remote_gstreamer_path_invalid":
      return "remoteAdmin.invalidGstreamerPath";
    default:
      return null;
  }
}

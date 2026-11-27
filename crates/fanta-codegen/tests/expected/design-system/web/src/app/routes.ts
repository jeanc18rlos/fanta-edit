export const routes = [
  { path: "/", screen: "Home" },
  { path: "/about", screen: "About" },
] as const;

export function navigate(path: string): void {
  window.location.hash = path;
}

export function currentPath(): string {
  return window.location.hash.slice(1) || "/";
}

import { useEffect, useState } from "react";
import { About } from "../screens/About/About";
import { Home } from "../screens/Home/Home";
import { currentPath } from "./routes";

export function App() {
  const [path, setPath] = useState(currentPath);
  useEffect(() => {
    const update = () => setPath(currentPath());
    window.addEventListener("hashchange", update);
    return () => window.removeEventListener("hashchange", update);
  }, []);
  switch (path) {
    case "/about":
      return <About />;
    default:
      return <Home />;
  }
}

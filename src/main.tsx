import { createRoot } from "react-dom/client";
import { connect } from "./api";
import App from "./App";
import "react-grid-layout/css/styles.css";
import "react-resizable/css/styles.css";
import "./styles.css";

connect().finally(() => createRoot(document.getElementById("root")!).render(<App />));

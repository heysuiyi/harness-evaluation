import React from "react";
import ReactDOM from "react-dom/client";
import { createBrowserRouter, RouterProvider } from "react-router-dom";
import { App } from "./app/App";
import "./app/tokens.css";
import "./app/styles.css";

document.querySelector('meta[name="theme-color"]')?.setAttribute(
  "content", getComputedStyle(document.documentElement).getPropertyValue("--surface-navigation").trim(),
);

const router = createBrowserRouter([{ path: "*", element: <App /> }]);

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <RouterProvider router={router} />
  </React.StrictMode>,
);

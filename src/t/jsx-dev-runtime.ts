import { Fragment, jsx, jsxs } from "./jsx-runtime";

export { Fragment };
export const jsxDEV = (type: any, props: any, key: any, fixed: boolean) => (fixed ? jsxs : jsx)(type, props, key);
export type { JSX } from "react";

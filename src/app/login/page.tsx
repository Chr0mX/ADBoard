import type { Metadata } from "next";
import { LoginPage } from "@/components/adboard/login-page";

/** The sign-in page. The agent sends every other page here until the browser is signed in (docs/auth.md). */
export const metadata: Metadata = {
  title: "Sign in · ADBoard",
  robots: { index: false, follow: false },
};

export default function Login() {
  return <LoginPage />;
}

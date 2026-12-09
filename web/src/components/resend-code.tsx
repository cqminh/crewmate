import { useEffect, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { api, errorMessage, unwrap } from "@/api/client";
import { Button } from "@/components/ui/button";

/** Nút "Gửi lại mã" có đếm ngược 60 giây (server cũng chặn gửi lại < 60 giây). */
export function ResendCode(props: { email: string; purpose: "verify" | "reset" }) {
  const [wait, setWait] = useState(60);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (wait <= 0) return;
    const t = setTimeout(() => setWait((w) => w - 1), 1000);
    return () => clearTimeout(t);
  }, [wait]);

  const resend = useMutation({
    mutationFn: async () =>
      unwrap(await api.POST("/api/auth/resend-code", { body: { email: props.email, purpose: props.purpose } })),
    onSuccess: (data) => {
      setNotice(data.message);
      setWait(60);
    },
    onError: (err) => setNotice(errorMessage(err)),
  });

  return (
    <div className="space-y-2 text-center">
      <Button
        type="button"
        variant="link"
        size="sm"
        disabled={wait > 0 || resend.isPending || !props.email}
        onClick={() => resend.mutate()}
      >
        {wait > 0 ? `Gửi lại mã sau ${wait} giây` : "Gửi lại mã"}
      </Button>
      {notice && <p className="text-xs text-muted-foreground">{notice}</p>}
    </div>
  );
}

import { REGEXP_ONLY_DIGITS } from "input-otp";

import { InputOTP, InputOTPGroup, InputOTPSlot } from "@/components/ui/input-otp";

const LENGTH = 6;

/**
 * Ô nhập mã 6 số dạng từng ô (dán cả mã được, bàn phím số trên điện thoại,
 * tự điền mã từ tin nhắn / email nếu trình duyệt hỗ trợ).
 */
export function CodeInput(props: { id: string; value: string; onChange: (v: string) => void }) {
  return (
    <InputOTP
      id={props.id}
      maxLength={LENGTH}
      pattern={REGEXP_ONLY_DIGITS}
      inputMode="numeric"
      autoComplete="one-time-code"
      autoFocus
      required
      containerClassName="justify-center"
      value={props.value}
      onChange={props.onChange}
      onPaste={(e) => {
        // Dán "123 456" hay "Mã: 123456" vẫn lấy được 6 số.
        const digits = e.clipboardData.getData("text").replace(/\D/g, "").slice(0, LENGTH);
        if (digits.length === LENGTH) {
          e.preventDefault();
          props.onChange(digits);
        }
      }}
    >
      <InputOTPGroup>
        {Array.from({ length: LENGTH }, (_, i) => (
          <InputOTPSlot key={i} index={i} className="h-12 w-11 text-lg" />
        ))}
      </InputOTPGroup>
    </InputOTP>
  );
}

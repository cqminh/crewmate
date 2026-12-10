import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

/** Ô tìm: gửi giá trị sau khi ngừng gõ 300ms. */
export function SearchInput(props: { placeholder: string; onSearch: (q: string) => void; defaultValue?: string }) {
  const [value, setValue] = useState(props.defaultValue ?? "");
  const { onSearch } = props;
  useEffect(() => {
    const t = setTimeout(() => onSearch(value.trim()), 300);
    return () => clearTimeout(t);
  }, [value, onSearch]);
  return (
    <Input
      className="max-w-sm"
      type="search"
      placeholder={props.placeholder}
      value={value}
      onChange={(e) => setValue(e.target.value)}
    />
  );
}

export function Pager(props: {
  page: { page: number; page_size: number; total: number };
  onPage: (page: number) => void;
}) {
  const { page, page_size, total } = props.page;
  const pages = Math.max(1, Math.ceil(total / page_size));
  return (
    <div className="flex items-center gap-2 text-sm text-muted-foreground">
      <span>
        {total} dòng · trang {page}/{pages}
      </span>
      <Button size="sm" variant="outline" disabled={page <= 1} onClick={() => props.onPage(page - 1)}>
        Trước
      </Button>
      <Button size="sm" variant="outline" disabled={page >= pages} onClick={() => props.onPage(page + 1)}>
        Sau
      </Button>
    </div>
  );
}

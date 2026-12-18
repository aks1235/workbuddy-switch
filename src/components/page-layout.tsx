import type { ComponentPropsWithoutRef, ReactNode } from "react";

import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";

/**
 * 页面级容器：统一最大宽度、水平/垂直内边距与 min-w-0。
 * 设置页等窄版页面通过 className 覆盖 max-width（如 "max-w-3xl"）。
 */
export function PageContainer({ className, ...props }: ComponentPropsWithoutRef<"div">) {
  return (
    <div
      className={cn(
        "mx-auto w-full min-w-0 max-w-[1180px] px-6 py-8 sm:px-8 sm:py-9",
        className,
      )}
      {...props}
    />
  );
}

export interface PageHeaderProps {
  title: ReactNode;
  description?: ReactNode;
  /** 右侧操作区（按钮、筛选器等）；窄屏下保持在同一行，空间不足时整体换到下一行并右对齐。 */
  actions?: ReactNode;
  /** 标题行下方的附加内容（如筛选 Tabs）。 */
  children?: ReactNode;
  /** 首次加载占位态：仅替换标题与副标题。 */
  loading?: boolean;
  className?: string;
}

/**
 * 全站统一的页面头部：
 * - 标题 28px、副标题 mt-2 text-sm leading-6 max-w-2xl；
 * - 缩窄窗口时标题列优先收缩、副标题先换行；标题列不足 18rem 后右侧操作区才整体换行；
 * - 头部底部间距统一 mb-6。
 */
export function PageHeader({
  title,
  description,
  actions,
  children,
  loading = false,
  className,
}: PageHeaderProps) {
  return (
    <header className={cn("mb-6 min-w-0", className)}>
      <div className="flex min-w-0 flex-wrap items-start justify-between gap-4">
        <div className="min-w-[min(18rem,100%)] flex-1">
          {loading ? (
            <div aria-hidden="true">
              <Skeleton className="h-8 w-40" />
              <Skeleton className="mt-2 h-5 w-64 max-w-full" />
            </div>
          ) : (
            <>
              <h1 className="text-[28px] font-semibold tracking-tight">{title}</h1>
              {description != null ? (
                <p className="mt-2 max-w-2xl text-sm leading-6 text-muted-foreground">{description}</p>
              ) : null}
            </>
          )}
        </div>
        {actions != null ? (
          <div className="ml-auto flex max-w-full shrink-0 flex-wrap items-center justify-end gap-2 pt-1">
            {actions}
          </div>
        ) : null}
      </div>
      {children != null ? <div className="mt-4 min-w-0">{children}</div> : null}
    </header>
  );
}

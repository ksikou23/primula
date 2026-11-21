type WindowOrderInfo = {
  exeName: string | null;
  lastActive: number | null;
};

export function compareWindowOrder(
  a: WindowOrderInfo,
  b: WindowOrderInfo,
  getHiddenExecutableIndex: (name: string) => number,
) {
  const indexA = a.exeName ? getHiddenExecutableIndex(a.exeName) : -1;
  const indexB = b.exeName ? getHiddenExecutableIndex(b.exeName) : -1;
  const groupOrder = Number(indexA >= 0) - Number(indexB >= 0);
  const activityOrder = (b.lastActive ?? 0) - (a.lastActive ?? 0);
  return groupOrder || indexA - indexB || activityOrder;
}

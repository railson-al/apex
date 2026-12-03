/** Props para tornar um elemento não-botão clicável acessível por teclado. */
export function pressable(onPress: () => void) {
  return {
    role: "button" as const,
    tabIndex: 0,
    onClick: onPress,
    onKeyDown: (e: { key: string; preventDefault: () => void; target: unknown; currentTarget: unknown }) => {
      if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
        e.preventDefault();
        onPress();
      }
    },
  };
}
